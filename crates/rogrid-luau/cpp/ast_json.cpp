#include "ast_json.h"

#include <cmath>
#include <cstdio>
#include <cstring>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace rogrid_luau
{

namespace
{

class JsonWriter
{
public:
    std::string out;

    void raw(const char* s)
    {
        out.append(s);
    }

    void string(const char* data, size_t len)
    {
        out.push_back('"');
        for (size_t i = 0; i < len; ++i)
        {
            unsigned char c = static_cast<unsigned char>(data[i]);
            switch (c)
            {
            case '"':
                out.append("\\\"");
                break;
            case '\\':
                out.append("\\\\");
                break;
            case '\b':
                out.append("\\b");
                break;
            case '\f':
                out.append("\\f");
                break;
            case '\n':
                out.append("\\n");
                break;
            case '\r':
                out.append("\\r");
                break;
            case '\t':
                out.append("\\t");
                break;
            default:
                if (c < 0x20)
                {
                    char buf[8];
                    std::snprintf(buf, sizeof(buf), "\\u%04x", c);
                    out.append(buf);
                }
                else
                {
                    out.push_back(static_cast<char>(c));
                }
                break;
            }
        }
        out.push_back('"');
    }

    void string(const char* cstr)
    {
        if (!cstr)
            string("", 0);
        else
            string(cstr, std::strlen(cstr));
    }

    void boolean(bool b)
    {
        out.append(b ? "true" : "false");
    }

    void uint32(unsigned int v)
    {
        out.append(std::to_string(v));
    }

    void number(double v)
    {
        if (!std::isfinite(v))
        {
            out.append("null");
            return;
        }
        char buf[64];
        std::snprintf(buf, sizeof(buf), "%.17g", v);
        out.append(buf);
    }

    void span(const Luau::Location& loc)
    {
        out.append("{\"begin\":{\"line\":");
        uint32(loc.begin.line);
        out.append(",\"column\":");
        uint32(loc.begin.column);
        out.append("},\"end\":{\"line\":");
        uint32(loc.end.line);
        out.append(",\"column\":");
        uint32(loc.end.column);
        out.append("}}");
    }
};

void writeType(JsonWriter& w, const Luau::AstType* ty);

void writeType(JsonWriter& w, const Luau::AstType* ty)
{
    if (!ty)
    {
        w.raw("{\"kind\":\"unknown\"}");
        return;
    }

    if (const auto* group = ty->as<Luau::AstTypeGroup>())
    {
        writeType(w, group->type);
        return;
    }

    if (const auto* opt = ty->as<Luau::AstTypeOptional>())
    {
        w.raw("{\"kind\":\"nil\",\"span\":");
        w.span(opt->location);
        w.raw("}");
        return;
    }

    if (const auto* ref = ty->as<Luau::AstTypeReference>())
    {
        if (!ref->prefix.has_value() && ref->name == "nil")
        {
            w.raw("{\"kind\":\"nil\",\"span\":");
            w.span(ref->location);
            w.raw("}");
            return;
        }

        w.raw("{\"kind\":\"reference\",\"prefix\":");
        if (ref->prefix.has_value())
            w.string(ref->prefix->value);
        else
            w.raw("null");
        w.raw(",\"name\":");
        w.string(ref->name.value);
        w.raw(",\"params\":[");
        bool first = true;
        for (const Luau::AstTypeOrPack& param : ref->parameters)
        {
            if (!first)
                w.raw(",");
            first = false;
            writeType(w, param.type);
        }
        w.raw("],\"span\":");
        w.span(ref->location);
        w.raw("}");
        return;
    }

    if (const auto* sb = ty->as<Luau::AstTypeSingletonBool>())
    {
        w.raw("{\"kind\":\"literal_bool\",\"value\":");
        w.boolean(sb->value);
        w.raw(",\"span\":");
        w.span(sb->location);
        w.raw("}");
        return;
    }

    if (const auto* ss = ty->as<Luau::AstTypeSingletonString>())
    {
        w.raw("{\"kind\":\"literal_string\",\"value\":");
        w.string(ss->value.data, ss->value.size);
        w.raw(",\"span\":");
        w.span(ss->location);
        w.raw("}");
        return;
    }

    if (const auto* un = ty->as<Luau::AstTypeUnion>())
    {
        w.raw("{\"kind\":\"union\",\"types\":[");
        for (size_t i = 0; i < un->types.size; ++i)
        {
            if (i > 0)
                w.raw(",");
            writeType(w, un->types.data[i]);
        }
        w.raw("],\"span\":");
        w.span(un->location);
        w.raw("}");
        return;
    }

    if (const auto* inter = ty->as<Luau::AstTypeIntersection>())
    {
        w.raw("{\"kind\":\"intersection\",\"types\":[");
        for (size_t i = 0; i < inter->types.size; ++i)
        {
            if (i > 0)
                w.raw(",");
            writeType(w, inter->types.data[i]);
        }
        w.raw("],\"span\":");
        w.span(inter->location);
        w.raw("}");
        return;
    }

    if (const auto* tbl = ty->as<Luau::AstTypeTable>())
    {
        w.raw("{\"kind\":\"table\",\"props\":[");
        for (size_t i = 0; i < tbl->props.size; ++i)
        {
            if (i > 0)
                w.raw(",");
            const Luau::AstTableProp& prop = tbl->props.data[i];
            w.raw("{\"name\":");
            w.string(prop.name.value);
            w.raw(",\"ty\":");
            writeType(w, prop.type);
            w.raw(",\"span\":");
            w.span(prop.location);
            w.raw("}");
        }
        w.raw("],\"indexer\":");
        if (tbl->indexer)
        {
            w.raw("{\"key\":");
            writeType(w, tbl->indexer->indexType);
            w.raw(",\"value\":");
            writeType(w, tbl->indexer->resultType);
            w.raw(",\"span\":");
            w.span(tbl->indexer->location);
            w.raw("}");
        }
        else
        {
            w.raw("null");
        }
        w.raw(",\"span\":");
        w.span(tbl->location);
        w.raw("}");
        return;
    }

    w.raw("{\"kind\":\"unsupported\",\"span\":");
    w.span(ty->location);
    w.raw("}");
}

const Luau::AstExpr* unwrapGroup(const Luau::AstExpr* expr)
{
    while (expr)
    {
        if (const auto* grp = expr->as<Luau::AstExprGroup>())
            expr = grp->expr;
        else
            break;
    }
    return expr;
}

bool tryExtractNumber(const Luau::AstExpr* expr, double& outValue)
{
    expr = unwrapGroup(expr);
    if (!expr)
        return false;
    if (const auto* n = expr->as<Luau::AstExprConstantNumber>())
    {
        outValue = n->value;
        return true;
    }
    if (const auto* un = expr->as<Luau::AstExprUnary>())
    {
        if (un->op == Luau::AstExprUnary::Op::Minus)
        {
            double inner = 0.0;
            if (tryExtractNumber(un->expr, inner))
            {
                outValue = -inner;
                return true;
            }
        }
    }
    return false;
}

void writeLiteralValue(JsonWriter& w, const Luau::AstExpr* expr);

void writeTableFields(JsonWriter& w, const Luau::AstExprTable* tbl)
{
    w.raw("\"fields\":[");
    bool first = true;
    std::vector<Luau::Location> nonRecordSpans;
    for (const Luau::AstExprTable::Item& item : tbl->items)
    {
        if (item.kind != Luau::AstExprTable::Item::Kind::Record || !item.key)
        {
            if (item.value)
                nonRecordSpans.push_back(item.value->location);
            else if (item.key)
                nonRecordSpans.push_back(item.key->location);
            else
                nonRecordSpans.push_back(tbl->location);
            continue;
        }
        const auto* keyStr = item.key->as<Luau::AstExprConstantString>();
        if (!keyStr)
        {
            nonRecordSpans.push_back(item.key->location);
            continue;
        }

        if (!first)
            w.raw(",");
        first = false;

        w.raw("{\"key\":");
        w.string(keyStr->value.data, keyStr->value.size);
        w.raw(",\"value\":");
        writeLiteralValue(w, item.value);
        w.raw(",\"span\":");
        w.span(item.value ? item.value->location : item.key->location);
        w.raw("}");
    }
    w.raw("],\"non_record_spans\":[");
    for (size_t i = 0; i < nonRecordSpans.size(); ++i)
    {
        if (i > 0)
            w.raw(",");
        w.span(nonRecordSpans[i]);
    }
    w.raw("]");
}

void writeLiteralValue(JsonWriter& w, const Luau::AstExpr* expr)
{
    expr = unwrapGroup(expr);
    if (!expr)
    {
        w.raw("{\"kind\":\"other\"}");
        return;
    }

    if (const auto* ta = expr->as<Luau::AstExprTypeAssertion>())
    {
        w.raw("{\"kind\":\"type_assertion\",\"ty\":");
        writeType(w, ta->annotation);
        w.raw("}");
        return;
    }

    if (expr->is<Luau::AstExprConstantNil>())
    {
        w.raw("{\"kind\":\"nil\"}");
        return;
    }

    if (const auto* b = expr->as<Luau::AstExprConstantBool>())
    {
        w.raw("{\"kind\":\"bool\",\"value\":");
        w.boolean(b->value);
        w.raw("}");
        return;
    }

    double numVal = 0.0;
    if (tryExtractNumber(expr, numVal))
    {
        w.raw("{\"kind\":\"number\",\"value\":");
        w.number(numVal);
        w.raw("}");
        return;
    }

    if (const auto* s = expr->as<Luau::AstExprConstantString>())
    {
        w.raw("{\"kind\":\"string\",\"value\":");
        w.string(s->value.data, s->value.size);
        w.raw("}");
        return;
    }

    if (const auto* tbl = expr->as<Luau::AstExprTable>())
    {
        w.raw("{\"kind\":\"table\",");
        writeTableFields(w, tbl);
        w.raw("}");
        return;
    }

    w.raw("{\"kind\":\"other\"}");
}

void writeCallArg(JsonWriter& w, const Luau::AstExpr* expr)
{
    expr = unwrapGroup(expr);
    if (!expr)
    {
        w.raw("{\"kind\":\"other\",\"span\":");
        w.span(Luau::Location());
        w.raw("}");
        return;
    }

    if (const auto* ta = expr->as<Luau::AstExprTypeAssertion>())
    {
        w.raw("{\"kind\":\"type_assertion\",\"expr\":");
        writeCallArg(w, ta->expr);
        w.raw(",\"ty\":");
        writeType(w, ta->annotation);
        w.raw(",\"span\":");
        w.span(ta->location);
        w.raw("}");
        return;
    }

    if (const auto* fn = expr->as<Luau::AstExprFunction>())
    {
        w.raw("{\"kind\":\"function\",\"params\":[");
        for (size_t i = 0; i < fn->args.size; ++i)
        {
            if (i > 0)
                w.raw(",");
            const Luau::AstLocal* arg = fn->args.data[i];
            w.raw("{\"name\":");
            w.string(arg->name.value);
            w.raw(",\"ty\":");
            if (arg->annotation)
                writeType(w, arg->annotation);
            else
                w.raw("null");
            w.raw(",\"span\":");
            w.span(arg->location);
            w.raw("}");
        }
        w.raw("],\"return_types\":[");
        if (fn->returnAnnotation)
        {
            if (const auto* pack = fn->returnAnnotation->as<Luau::AstTypePackExplicit>())
            {
                for (size_t i = 0; i < pack->typeList.types.size; ++i)
                {
                    if (i > 0)
                        w.raw(",");
                    writeType(w, pack->typeList.types.data[i]);
                }
                if (pack->typeList.tailType)
                {
                    if (pack->typeList.types.size > 0)
                        w.raw(",");
                    w.raw("{\"kind\":\"unsupported\",\"span\":");
                    w.span(pack->typeList.tailType->location);
                    w.raw("}");
                }
            }
            else
            {
                // Variadic (`...T`) or generic (`R...`) return packs are not concrete boundary types.
                w.raw("{\"kind\":\"unsupported\",\"span\":");
                w.span(fn->returnAnnotation->location);
                w.raw("}");
            }
        }
        w.raw("],\"is_vararg\":");
        w.boolean(fn->vararg);
        w.raw(",\"span\":");
        w.span(fn->location);
        w.raw("}");
        return;
    }

    if (const auto* tbl = expr->as<Luau::AstExprTable>())
    {
        w.raw("{\"kind\":\"table\",");
        writeTableFields(w, tbl);
        w.raw(",\"span\":");
        w.span(tbl->location);
        w.raw("}");
        return;
    }

    if (expr->is<Luau::AstExprConstantNil>())
    {
        w.raw("{\"kind\":\"nil\",\"span\":");
        w.span(expr->location);
        w.raw("}");
        return;
    }

    if (const auto* b = expr->as<Luau::AstExprConstantBool>())
    {
        w.raw("{\"kind\":\"bool\",\"value\":");
        w.boolean(b->value);
        w.raw(",\"span\":");
        w.span(b->location);
        w.raw("}");
        return;
    }

    double numVal = 0.0;
    if (tryExtractNumber(expr, numVal))
    {
        w.raw("{\"kind\":\"number\",\"value\":");
        w.number(numVal);
        w.raw(",\"span\":");
        w.span(expr->location);
        w.raw("}");
        return;
    }

    if (const auto* s = expr->as<Luau::AstExprConstantString>())
    {
        w.raw("{\"kind\":\"string\",\"value\":");
        w.string(s->value.data, s->value.size);
        w.raw(",\"span\":");
        w.span(s->location);
        w.raw("}");
        return;
    }

    w.raw("{\"kind\":\"other\",\"span\":");
    w.span(expr->location);
    w.raw("}");
}

struct MemberCallCandidate
{
    std::string objectName;
    std::string methodName;
    std::string requireTarget;
    const Luau::AstExprCall* call;
    bool topLevel;
    std::string bindingName;
    bool hasBindingName;
    const Luau::AstType* bindingAnnotation;
};

bool parseMemberCallOnBindings(
    const Luau::AstExpr* expr,
    const std::unordered_map<const Luau::AstLocal*, std::string>& trackedLocals,
    std::string& outObject,
    std::string& outMethod,
    std::string& outRequireTarget,
    const Luau::AstExprCall*& outCall,
    const Luau::AstType*& outAssertionType
)
{
    outAssertionType = nullptr;
    expr = unwrapGroup(expr);
    if (const auto* ta = expr ? expr->as<Luau::AstExprTypeAssertion>() : nullptr)
    {
        outAssertionType = ta->annotation;
        expr = unwrapGroup(ta->expr);
    }

    const auto* call = expr ? expr->as<Luau::AstExprCall>() : nullptr;
    if (!call || call->self || !call->func)
        return false;

    const auto* idx = call->func->as<Luau::AstExprIndexName>();
    if (!idx || !idx->expr || !idx->index.value)
        return false;

    const Luau::AstExpr* objExpr = unwrapGroup(idx->expr);
    if (const auto* localObj = objExpr ? objExpr->as<Luau::AstExprLocal>() : nullptr)
    {
        if (!localObj->local)
            return false;

        auto it = trackedLocals.find(localObj->local);
        if (it == trackedLocals.end())
            return false;

        outObject = localObj->local->name.value;
        outMethod = idx->index.value;
        outRequireTarget = it->second;
        outCall = call;
        return true;
    }

    if (const auto* reqStr = tryExtractRequireTarget(objExpr))
    {
        outObject.clear();
        outMethod = idx->index.value;
        outRequireTarget.assign(reqStr->value.data, reqStr->value.size);
        outCall = call;
        return true;
    }

    return false;
}

void recordTopLevelMemberCall(
    const Luau::AstExpr* expr,
    const std::unordered_map<const Luau::AstLocal*, std::string>& trackedLocals,
    std::unordered_set<const Luau::AstExprCall*>& seenCalls,
    std::vector<MemberCallCandidate>& out,
    const char* bindingName,
    const Luau::AstType* bindingAnnotation
)
{
    std::string obj;
    std::string method;
    std::string reqTarget;
    const Luau::AstExprCall* matched = nullptr;
    const Luau::AstType* assertionType = nullptr;
    if (!parseMemberCallOnBindings(expr, trackedLocals, obj, method, reqTarget, matched, assertionType))
        return;

    if (!seenCalls.insert(matched).second)
        return;

    const Luau::AstType* effectiveAnnotation = bindingAnnotation ? bindingAnnotation : assertionType;
    out.push_back({
        obj,
        method,
        reqTarget,
        matched,
        true,
        bindingName ? bindingName : "",
        bindingName != nullptr,
        effectiveAnnotation,
    });
}

struct NestedMemberCallVisitor : Luau::AstVisitor
{
    std::unordered_map<const Luau::AstLocal*, std::string>& trackedLocals;
    std::unordered_set<const Luau::AstExprCall*>& seenCalls;
    std::vector<MemberCallCandidate>& out;

    NestedMemberCallVisitor(
        std::unordered_map<const Luau::AstLocal*, std::string>& tracked,
        std::unordered_set<const Luau::AstExprCall*>& seen,
        std::vector<MemberCallCandidate>& target
    )
        : trackedLocals(tracked)
        , seenCalls(seen)
        , out(target)
    {
    }

    bool visit(Luau::AstStatLocal* local) override
    {
        for (size_t i = 0; i < local->vars.size && i < local->values.size; ++i)
        {
            const Luau::AstLocal* var = local->vars.data[i];
            const Luau::AstExpr* val = local->values.data[i];
            if (!var || !val)
                continue;
            if (const auto* str = tryExtractRequireTarget(val))
            {
                trackedLocals.emplace(var, std::string(str->value.data, str->value.size));
            }
        }
        return true;
    }

    bool visit(Luau::AstExprCall* call) override
    {
        if (!seenCalls.count(call))
        {
            std::string obj;
            std::string method;
            std::string reqTarget;
            const Luau::AstExprCall* matched = nullptr;
            const Luau::AstType* assertionType = nullptr;
            if (parseMemberCallOnBindings(call, trackedLocals, obj, method, reqTarget, matched, assertionType))
            {
                seenCalls.insert(matched);
                out.push_back({obj, method, reqTarget, matched, false, "", false, nullptr});
            }
        }
        return true;
    }
};

struct ExportedCallCandidate
{
    std::string exportName;
    std::string objectName;
    std::string methodName;
    std::string requireTarget;
    const Luau::AstExprCall* call;
};

struct LocalCallBinding
{
    std::string objectName;
    std::string methodName;
    std::string requireTarget;
    const Luau::AstExprCall* call;
};

void recordLocalCallBinding(
    const Luau::AstLocal* var,
    const Luau::AstExpr* expr,
    const std::unordered_map<const Luau::AstLocal*, std::string>& trackedLocals,
    std::unordered_map<const Luau::AstLocal*, LocalCallBinding>& localCallBindings
)
{
    if (!var)
        return;

    std::string objName;
    std::string methodName;
    std::string reqTarget;
    const Luau::AstExprCall* call = nullptr;
    const Luau::AstType* unusedAssertion = nullptr;
    if (parseMemberCallOnBindings(expr, trackedLocals, objName, methodName, reqTarget, call, unusedAssertion))
    {
        localCallBindings[var] = {std::move(objName), std::move(methodName), std::move(reqTarget), call};
        return;
    }

    const Luau::AstExpr* unwrapped = unwrapGroup(expr);
    if (const auto* localExpr = unwrapped ? unwrapped->as<Luau::AstExprLocal>() : nullptr)
    {
        if (localExpr->local)
        {
            auto it = localCallBindings.find(localExpr->local);
            if (it != localCallBindings.end())
            {
                LocalCallBinding copied = it->second;
                localCallBindings[var] = std::move(copied);
                return;
            }
        }
    }

    localCallBindings.erase(var);
}

void tryCollectMemberCall(
    const std::string& exportName,
    const Luau::AstExpr* expr,
    const std::unordered_map<const Luau::AstLocal*, std::string>& trackedLocals,
    const std::unordered_map<const Luau::AstLocal*, LocalCallBinding>& localCallBindings,
    std::vector<ExportedCallCandidate>& out
)
{
    std::string objName;
    std::string methodName;
    std::string reqTarget;
    const Luau::AstExprCall* call = nullptr;
    const Luau::AstType* unusedAssertion = nullptr;
    if (parseMemberCallOnBindings(expr, trackedLocals, objName, methodName, reqTarget, call, unusedAssertion))
    {
        out.push_back({exportName, std::move(objName), std::move(methodName), std::move(reqTarget), call});
        return;
    }

    const Luau::AstExpr* unwrapped = unwrapGroup(expr);
    if (const auto* localExpr = unwrapped ? unwrapped->as<Luau::AstExprLocal>() : nullptr)
    {
        if (localExpr->local)
        {
            auto it = localCallBindings.find(localExpr->local);
            if (it != localCallBindings.end())
            {
                const LocalCallBinding& binding = it->second;
                out.push_back({
                    exportName,
                    binding.objectName,
                    binding.methodName,
                    binding.requireTarget,
                    binding.call,
                });
            }
        }
    }
}

void collectTableExports(
    const Luau::AstExprTable* tbl,
    const std::unordered_map<const Luau::AstLocal*, std::string>& trackedLocals,
    const std::unordered_map<const Luau::AstLocal*, LocalCallBinding>& localCallBindings,
    std::vector<ExportedCallCandidate>& out
)
{
    if (!tbl)
        return;

    for (const Luau::AstExprTable::Item& item : tbl->items)
    {
        if (item.kind != Luau::AstExprTable::Item::Kind::Record || !item.key)
            continue;
        const auto* keyStr = item.key->as<Luau::AstExprConstantString>();
        if (!keyStr)
            continue;
        std::string exportName(keyStr->value.data, keyStr->value.size);
        tryCollectMemberCall(exportName, item.value, trackedLocals, localCallBindings, out);
    }
}

} // namespace

const Luau::AstExprConstantString* tryExtractRequireTarget(const Luau::AstExpr* expr)
{
    expr = unwrapGroup(expr);
    const auto* call = expr ? expr->as<Luau::AstExprCall>() : nullptr;
    if (!call || call->self || call->args.size != 1 || !call->func)
        return nullptr;

    const auto* global = call->func->as<Luau::AstExprGlobal>();
    if (!global || global->name != "require")
        return nullptr;

    return call->args.data[0] ? call->args.data[0]->as<Luau::AstExprConstantString>() : nullptr;
}

std::string serializeModuleDetailsJson(const Luau::AstStatBlock* root)
{
    JsonWriter w;
    if (!root)
        return "{\"require_bindings\":[],\"type_aliases\":[],\"exported_calls\":[],\"member_calls\":[]}";

    struct RequireBinding
    {
        std::string binding;
        std::string target;
        Luau::Location span;
    };

    std::vector<RequireBinding> requireBindings;
    std::unordered_map<const Luau::AstLocal*, std::string> requireBindingLocals;
    std::vector<const Luau::AstStatTypeAlias*> typeAliases;
    std::vector<ExportedCallCandidate> exportedCalls;
    std::vector<MemberCallCandidate> memberCalls;
    std::unordered_set<const Luau::AstExprCall*> seenMemberCalls;

    // Key by AstLocal pointer so shadowed `local M = {}` declarations never bleed into each other.
    std::unordered_map<const Luau::AstLocal*, std::vector<ExportedCallCandidate>> localTableCandidates;
    std::unordered_map<const Luau::AstLocal*, LocalCallBinding> localCallBindings;

    for (const Luau::AstStat* stat : root->body)
    {
        if (const auto* local = stat->as<Luau::AstStatLocal>())
        {
            for (size_t i = 0; i < local->vars.size && i < local->values.size; ++i)
            {
                const Luau::AstLocal* var = local->vars.data[i];
                const Luau::AstExpr* val = local->values.data[i];
                if (!var || !val)
                    continue;

                // Record `local X = require("...")`
                if (const auto* str = tryExtractRequireTarget(val))
                {
                    std::string target(str->value.data, str->value.size);
                    requireBindings.push_back({
                        var->name.value,
                        target,
                        str->location,
                    });
                    requireBindingLocals[var] = std::move(target);
                }

                // Record top-level `local x[: T] = obj.method(...)` (exported or non-exported)
                recordTopLevelMemberCall(
                    val,
                    requireBindingLocals,
                    seenMemberCalls,
                    memberCalls,
                    var->name.value,
                    var->annotation
                );

                // Track `local x = obj.method(...)` so `return { foo = x }` or `M.foo = x` resolves cleanly.
                recordLocalCallBinding(var, val, requireBindingLocals, localCallBindings);

                // Record `export const foo = obj.method(...)` / `export local foo = obj.method(...)`
                if (local->isExported)
                {
                    tryCollectMemberCall(
                        var->name.value,
                        val,
                        requireBindingLocals,
                        localCallBindings,
                        exportedCalls
                    );
                }
                else if (const auto* tbl = val->as<Luau::AstExprTable>())
                {
                    collectTableExports(
                        tbl,
                        requireBindingLocals,
                        localCallBindings,
                        localTableCandidates[var]
                    );
                    for (const Luau::AstExprTable::Item& item : tbl->items)
                    {
                        recordTopLevelMemberCall(
                            item.value,
                            requireBindingLocals,
                            seenMemberCalls,
                            memberCalls,
                            nullptr,
                            nullptr
                        );
                    }
                }
            }
        }
        else if (const auto* exprStat = stat->as<Luau::AstStatExpr>())
        {
            recordTopLevelMemberCall(
                exprStat->expr,
                requireBindingLocals,
                seenMemberCalls,
                memberCalls,
                nullptr,
                nullptr
            );
        }
        else if (const auto* assign = stat->as<Luau::AstStatAssign>())
        {
            for (size_t i = 0; i < assign->vars.size && i < assign->values.size; ++i)
            {
                const char* assignBindingName = nullptr;
                const Luau::AstType* assignBindingAnnotation = nullptr;
                if (const auto* localLhs = assign->vars.data[i] ? assign->vars.data[i]->as<Luau::AstExprLocal>() : nullptr)
                {
                    if (localLhs->local)
                    {
                        assignBindingName = localLhs->local->name.value;
                        assignBindingAnnotation = localLhs->local->annotation;
                        recordLocalCallBinding(
                            localLhs->local,
                            assign->values.data[i],
                            requireBindingLocals,
                            localCallBindings
                        );
                    }
                }
                recordTopLevelMemberCall(
                    assign->values.data[i],
                    requireBindingLocals,
                    seenMemberCalls,
                    memberCalls,
                    assignBindingName,
                    assignBindingAnnotation
                );

                const auto* idx = assign->vars.data[i] ? assign->vars.data[i]->as<Luau::AstExprIndexName>() : nullptr;
                if (!idx || !idx->expr || !idx->index.value)
                    continue;
                if (const auto* localVar = idx->expr->as<Luau::AstExprLocal>())
                {
                    if (localVar->local && localTableCandidates.count(localVar->local))
                    {
                        tryCollectMemberCall(
                            idx->index.value,
                            assign->values.data[i],
                            requireBindingLocals,
                            localCallBindings,
                            localTableCandidates[localVar->local]
                        );
                    }
                }
            }
        }
        else if (const auto* ret = stat->as<Luau::AstStatReturn>())
        {
            if (ret->list.size == 1 && ret->list.data[0])
            {
                if (const auto* tbl = ret->list.data[0]->as<Luau::AstExprTable>())
                {
                    collectTableExports(tbl, requireBindingLocals, localCallBindings, exportedCalls);
                    for (const Luau::AstExprTable::Item& item : tbl->items)
                    {
                        recordTopLevelMemberCall(
                            item.value,
                            requireBindingLocals,
                            seenMemberCalls,
                            memberCalls,
                            nullptr,
                            nullptr
                        );
                    }
                }
                else if (const auto* localVar = ret->list.data[0]->as<Luau::AstExprLocal>())
                {
                    if (localVar->local)
                    {
                        auto it = localTableCandidates.find(localVar->local);
                        if (it != localTableCandidates.end())
                        {
                            for (const auto& candidate : it->second)
                                exportedCalls.push_back(candidate);
                        }
                    }
                }
                else
                {
                    recordTopLevelMemberCall(
                        ret->list.data[0],
                        requireBindingLocals,
                        seenMemberCalls,
                        memberCalls,
                        nullptr,
                        nullptr
                    );
                }
            }
        }
        else if (const auto* alias = stat->as<Luau::AstStatTypeAlias>())
        {
            typeAliases.push_back(alias);
        }
    }

    {
        NestedMemberCallVisitor visitor(requireBindingLocals, seenMemberCalls, memberCalls);
        const_cast<Luau::AstStatBlock*>(root)->visit(&visitor);
    }

    w.raw("{\"require_bindings\":[");
    for (size_t i = 0; i < requireBindings.size(); ++i)
    {
        if (i > 0)
            w.raw(",");
        const auto& rb = requireBindings[i];
        w.raw("{\"binding\":");
        w.string(rb.binding.data(), rb.binding.size());
        w.raw(",\"target\":");
        w.string(rb.target.data(), rb.target.size());
        w.raw(",\"span\":");
        w.span(rb.span);
        w.raw("}");
    }

    w.raw("],\"type_aliases\":[");
    for (size_t i = 0; i < typeAliases.size(); ++i)
    {
        if (i > 0)
            w.raw(",");
        const auto* ta = typeAliases[i];
        w.raw("{\"name\":");
        w.string(ta->name.value);
        w.raw(",\"exported\":");
        w.boolean(ta->exported);
        w.raw(",\"ty\":");
        writeType(w, ta->type);
        w.raw(",\"span\":");
        w.span(ta->location);
        w.raw("}");
    }

    w.raw("],\"exported_calls\":[");
    for (size_t i = 0; i < exportedCalls.size(); ++i)
    {
        if (i > 0)
            w.raw(",");
        const auto& ec = exportedCalls[i];
        w.raw("{\"export_name\":");
        w.string(ec.exportName.data(), ec.exportName.size());
        w.raw(",\"object\":");
        w.string(ec.objectName.data(), ec.objectName.size());
        w.raw(",\"method\":");
        w.string(ec.methodName.data(), ec.methodName.size());
        w.raw(",\"require_target\":");
        w.string(ec.requireTarget.data(), ec.requireTarget.size());
        w.raw(",\"args\":[");
        for (size_t a = 0; a < ec.call->args.size; ++a)
        {
            if (a > 0)
                w.raw(",");
            writeCallArg(w, ec.call->args.data[a]);
        }
        w.raw("],\"span\":");
        w.span(ec.call->location);
        w.raw("}");
    }

    w.raw("],\"member_calls\":[");
    for (size_t i = 0; i < memberCalls.size(); ++i)
    {
        if (i > 0)
            w.raw(",");
        const auto& mc = memberCalls[i];
        w.raw("{\"object\":");
        w.string(mc.objectName.data(), mc.objectName.size());
        w.raw(",\"method\":");
        w.string(mc.methodName.data(), mc.methodName.size());
        w.raw(",\"require_target\":");
        w.string(mc.requireTarget.data(), mc.requireTarget.size());
        w.raw(",\"args\":[");
        for (size_t a = 0; a < mc.call->args.size; ++a)
        {
            if (a > 0)
                w.raw(",");
            writeCallArg(w, mc.call->args.data[a]);
        }
        w.raw("],\"top_level\":");
        w.boolean(mc.topLevel);
        w.raw(",\"binding_name\":");
        if (mc.hasBindingName)
            w.string(mc.bindingName.data(), mc.bindingName.size());
        else
            w.raw("null");
        w.raw(",\"binding_annotation\":");
        if (mc.bindingAnnotation)
            writeType(w, mc.bindingAnnotation);
        else
            w.raw("null");
        w.raw(",\"span\":");
        w.span(mc.call->location);
        w.raw("}");
    }
    w.raw("]}");

    return w.out;
}

} // namespace rogrid_luau
