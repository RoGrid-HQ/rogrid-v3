#include "bridge.h"
#include "ast_json.h"

#include "Luau/Allocator.h"
#include "Luau/Ast.h"
#include "Luau/Common.h"
#include "Luau/Location.h"
#include "Luau/ParseOptions.h"
#include "Luau/Parser.h"

#include <cstring>
#include <string>
#include <vector>

namespace
{

RoGridLuauSpan convertSpan(const Luau::Location& loc)
{
    RoGridLuauSpan span{};
    span.begin.line = loc.begin.line;
    span.begin.column = loc.begin.column;
    span.end.line = loc.end.line;
    span.end.column = loc.end.column;
    return span;
}

struct OwnedParseResult
{
    RoGridLuauParseResult ffi{};

    std::vector<std::string> ownedStrings;
    std::vector<RoGridLuauHotComment> hotComments;
    std::vector<RoGridLuauError> errors;
    std::vector<RoGridLuauTopLevelStat> stats;
    std::vector<RoGridLuauRequireCall> requireCalls;
    std::string detailsJson;
};

struct StringRef
{
    size_t index;
    bool present;
};

StringRef storeString(std::vector<std::string>& storage, const char* str)
{
    if (!str)
        return {0, false};
    size_t idx = storage.size();
    storage.emplace_back(str);
    return {idx, true};
}

StringRef storeString(std::vector<std::string>& storage, const char* data, size_t len)
{
    if (!data)
        return {0, false};
    size_t idx = storage.size();
    storage.emplace_back(data, len);
    return {idx, true};
}

StringRef storeString(std::vector<std::string>& storage, const std::string& str)
{
    size_t idx = storage.size();
    storage.push_back(str);
    return {idx, true};
}

class RequireCollector : public Luau::AstVisitor
{
public:
    RequireCollector(
        std::vector<std::string>& ownedStrings,
        std::vector<RoGridLuauRequireCall>& requireCalls,
        std::vector<StringRef>& requireStrings
    )
        : ownedStrings(ownedStrings)
        , requireCalls(requireCalls)
        , requireStrings(requireStrings)
    {
    }

    bool visit(Luau::AstExprCall* call) override
    {
        if (!call->self && call->args.size == 1)
        {
            if (auto* global = call->func ? call->func->as<Luau::AstExprGlobal>() : nullptr)
            {
                if (global->name == "require")
                {
                    if (auto* str = call->args.data[0] ? call->args.data[0]->as<Luau::AstExprConstantString>() : nullptr)
                    {
                        RoGridLuauRequireCall item{};
                        item.call_span = convertSpan(call->location);
                        item.arg_span = convertSpan(str->location);
                        requireCalls.push_back(item);
                        requireStrings.push_back(storeString(ownedStrings, str->value.data, str->value.size));
                    }
                }
            }
        }
        return true;
    }

private:
    std::vector<std::string>& ownedStrings;
    std::vector<RoGridLuauRequireCall>& requireCalls;
    std::vector<StringRef>& requireStrings;
};

} // namespace

extern "C" bool rogrid_luau_set_bool_flag(const char* name_ptr, size_t name_len, bool value)
{
    if (!name_ptr || name_len == 0)
        return false;

    for (Luau::FValue<bool>* flag = Luau::FValue<bool>::list; flag; flag = flag->next)
    {
        if (std::strlen(flag->name) == name_len && std::memcmp(flag->name, name_ptr, name_len) == 0)
        {
            flag->value = value;
            return true;
        }
    }

    return false;
}

extern "C" RoGridLuauParseResult* rogrid_luau_parse(const char* source_ptr, size_t source_len, bool capture_comments)
{
    auto* owned = new OwnedParseResult();
    owned->ffi.owner = owned;

    const char* safePtr = source_ptr ? source_ptr : "";
    Luau::Allocator allocator;
    Luau::AstNameTable names(allocator);

    Luau::ParseOptions options;
    options.captureComments = capture_comments;
    options.storeCstData = false;

    Luau::ParseResult result = Luau::Parser::parse(safePtr, source_len, names, allocator, options);

    owned->ffi.lines = result.lines;

    std::vector<StringRef> hotCommentStrings;
    hotCommentStrings.reserve(result.hotcomments.size());
    owned->hotComments.reserve(result.hotcomments.size());
    for (const Luau::HotComment& hc : result.hotcomments)
    {
        hotCommentStrings.push_back(storeString(owned->ownedStrings, hc.content));
        RoGridLuauHotComment item{};
        item.header = hc.header;
        item.span = convertSpan(hc.location);
        owned->hotComments.push_back(item);
    }

    std::vector<StringRef> errorStrings;
    errorStrings.reserve(result.errors.size());
    owned->errors.reserve(result.errors.size());
    for (const Luau::ParseError& err : result.errors)
    {
        errorStrings.push_back(storeString(owned->ownedStrings, err.getMessage()));
        RoGridLuauError item{};
        item.span = convertSpan(err.getLocation());
        owned->errors.push_back(item);
    }

    std::vector<StringRef> statStrings;
    std::vector<StringRef> requireStrings;
    if (result.root)
    {
        RequireCollector collector(owned->ownedStrings, owned->requireCalls, requireStrings);
        result.root->visit(&collector);

        statStrings.reserve(result.root->body.size);
        owned->stats.reserve(result.root->body.size);

        for (Luau::AstStat* stat : result.root->body)
        {
            RoGridLuauTopLevelStat item{};
            item.span = convertSpan(stat->location);
            item.exported = false;
            item.is_const = false;
            StringRef nameRef{0, false};

            if (auto* local = stat->as<Luau::AstStatLocal>())
            {
                item.kind = ROGRID_LUAU_STAT_LOCAL;
                item.exported = local->isExported;
                item.is_const = local->isConst;
                if (local->vars.size > 0 && local->vars.data[0])
                    nameRef = storeString(owned->ownedStrings, local->vars.data[0]->name.value);
            }
            else if (auto* localFn = stat->as<Luau::AstStatLocalFunction>())
            {
                item.kind = ROGRID_LUAU_STAT_LOCAL_FUNCTION;
                item.is_const = localFn->isConst;
                if (localFn->name)
                {
                    item.exported = localFn->name->isExported;
                    nameRef = storeString(owned->ownedStrings, localFn->name->name.value);
                }
            }
            else if (auto* fn = stat->as<Luau::AstStatFunction>())
            {
                item.kind = ROGRID_LUAU_STAT_FUNCTION;
                if (auto* global = fn->name ? fn->name->as<Luau::AstExprGlobal>() : nullptr)
                    nameRef = storeString(owned->ownedStrings, global->name.value);
                else if (auto* localName = fn->name ? fn->name->as<Luau::AstExprLocal>() : nullptr)
                {
                    if (localName->local)
                        nameRef = storeString(owned->ownedStrings, localName->local->name.value);
                }
                else if (auto* idx = fn->name ? fn->name->as<Luau::AstExprIndexName>() : nullptr)
                    nameRef = storeString(owned->ownedStrings, idx->index.value);
            }
            else if (auto* typeAlias = stat->as<Luau::AstStatTypeAlias>())
            {
                item.kind = ROGRID_LUAU_STAT_TYPE_ALIAS;
                item.exported = typeAlias->exported;
                nameRef = storeString(owned->ownedStrings, typeAlias->name.value);
            }
            else if (auto* typeFn = stat->as<Luau::AstStatTypeFunction>())
            {
                item.kind = ROGRID_LUAU_STAT_TYPE_FUNCTION;
                item.exported = typeFn->exported;
                nameRef = storeString(owned->ownedStrings, typeFn->name.value);
            }
            else if (stat->is<Luau::AstStatReturn>())
            {
                item.kind = ROGRID_LUAU_STAT_RETURN;
            }
            else if (stat->is<Luau::AstStatExpr>())
            {
                item.kind = ROGRID_LUAU_STAT_EXPR;
            }
            else if (stat->is<Luau::AstStatAssign>())
            {
                item.kind = ROGRID_LUAU_STAT_ASSIGN;
            }
            else
            {
                item.kind = ROGRID_LUAU_STAT_OTHER;
            }

            statStrings.push_back(nameRef);
            owned->stats.push_back(item);
        }
    }

    for (size_t i = 0; i < owned->hotComments.size(); ++i)
    {
        if (hotCommentStrings[i].present)
        {
            const std::string& s = owned->ownedStrings[hotCommentStrings[i].index];
            owned->hotComments[i].content_ptr = s.data();
            owned->hotComments[i].content_len = s.size();
        }
    }

    for (size_t i = 0; i < owned->errors.size(); ++i)
    {
        if (errorStrings[i].present)
        {
            const std::string& s = owned->ownedStrings[errorStrings[i].index];
            owned->errors[i].message_ptr = s.data();
            owned->errors[i].message_len = s.size();
        }
    }

    for (size_t i = 0; i < owned->stats.size(); ++i)
    {
        if (statStrings[i].present)
        {
            const std::string& s = owned->ownedStrings[statStrings[i].index];
            owned->stats[i].name_ptr = s.data();
            owned->stats[i].name_len = s.size();
        }
    }

    for (size_t i = 0; i < owned->requireCalls.size(); ++i)
    {
        if (requireStrings[i].present)
        {
            const std::string& s = owned->ownedStrings[requireStrings[i].index];
            owned->requireCalls[i].target_ptr = s.data();
            owned->requireCalls[i].target_len = s.size();
        }
    }

    owned->ffi.hot_comments = owned->hotComments.empty() ? nullptr : owned->hotComments.data();
    owned->ffi.hot_comments_len = owned->hotComments.size();

    owned->ffi.errors = owned->errors.empty() ? nullptr : owned->errors.data();
    owned->ffi.errors_len = owned->errors.size();

    owned->ffi.stats = owned->stats.empty() ? nullptr : owned->stats.data();
    owned->ffi.stats_len = owned->stats.size();

    owned->ffi.require_calls = owned->requireCalls.empty() ? nullptr : owned->requireCalls.data();
    owned->ffi.require_calls_len = owned->requireCalls.size();

    owned->detailsJson = rogrid_luau::serializeModuleDetailsJson(result.root);
    owned->ffi.details_json_ptr = owned->detailsJson.data();
    owned->ffi.details_json_len = owned->detailsJson.size();

    return &owned->ffi;
}

extern "C" void rogrid_luau_parse_result_free(RoGridLuauParseResult* result)
{
    if (!result)
        return;

    auto* owned = static_cast<OwnedParseResult*>(result->owner);
    delete owned;
}
