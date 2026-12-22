#include "ast_json.h"

#include <cmath>
#include <cstdio>
#include <cstring>
#include <string>
#include <unordered_map>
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

void writeCallArg(JsonWriter& w, const Luau::AstExpr* expr)
{
    if (const auto* fn = expr ? expr->as<Luau::AstExprFunction>() : nullptr)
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

    if (const auto* tbl = expr ? expr->as<Luau::AstExprTable>() : nullptr)
    {
        w.raw("{\"kind\":\"table\",\"fields\":[");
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
            if (item.value && item.value->is<Luau::AstExprConstantNil>())
            {
                w.raw("{\"kind\":\"nil\"}");
            }
            else if (const auto* b = item.value ? item.value->as<Luau::AstExprConstantBool>() : nullptr)
            {
                w.raw("{\"kind\":\"bool\",\"value\":");
                w.boolean(b->value);
                w.raw("}");
            }
            else if (const auto* n = item.value ? item.value->as<Luau::AstExprConstantNumber>() : nullptr)
            {
                w.raw("{\"kind\":\"number\",\"value\":");
                w.number(n->value);
                w.raw("}");
            }
            else if (const auto* s = item.value ? item.value->as<Luau::AstExprConstantString>() : nullptr)
            {
                w.raw("{\"kind\":\"string\",\"value\":");
                w.string(s->value.data, s->value.size);
                w.raw("}");
            }
            else
            {
                w.raw("{\"kind\":\"other\"}");
            }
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
        w.raw("],\"span\":");
        w.span(tbl->location);
        w.raw("}");
        return;
    }

    w.raw("{\"kind\":\"other\",\"span\":");
    if (expr)
        w.span(expr->location);
    else
        w.span(Luau::Location());
    w.raw("}");
}

struct ExportedCallCandidate
{
    std::string exportName;
    std::string objectName;
    std::string methodName;
    const Luau::AstExprCall* call;
};

void tryCollectMemberCall(
    const std::string& exportName,
    const Luau::AstExpr* expr,
    std::vector<ExportedCallCandidate>& out
)
{
    const auto* call = expr ? expr->as<Luau::AstExprCall>() : nullptr;
    if (!call || call->self || !call->func)
        return;

    const auto* idx = call->func->as<Luau::AstExprIndexName>();
    if (!idx || !idx->expr)
        return;

    const char* objName = nullptr;
    if (const auto* localObj = idx->expr->as<Luau::AstExprLocal>())
    {
        if (localObj->local)
            objName = localObj->local->name.value;
    }
    else if (const auto* globalObj = idx->expr->as<Luau::AstExprGlobal>())
    {
        objName = globalObj->name.value;
    }

    if (!objName || !idx->index.value)
        return;

    out.push_back({exportName, objName, idx->index.value, call});
}

void collectTableExports(const Luau::AstExprTable* tbl, std::vector<ExportedCallCandidate>& out)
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
        tryCollectMemberCall(exportName, item.value, out);
    }
}

} // namespace

const Luau::AstExprConstantString* tryExtractRequireTarget(const Luau::AstExpr* expr)
{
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
        return "{\"require_bindings\":[],\"type_aliases\":[],\"exported_calls\":[]}";

    struct RequireBinding
    {
        std::string binding;
        std::string target;
        Luau::Location span;
    };

    std::vector<RequireBinding> requireBindings;
    std::vector<const Luau::AstStatTypeAlias*> typeAliases;
    std::vector<ExportedCallCandidate> exportedCalls;

    // Key by AstLocal pointer so shadowed `local M = {}` declarations never bleed into each other.
    std::unordered_map<const Luau::AstLocal*, std::vector<ExportedCallCandidate>> localTableCandidates;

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
                    requireBindings.push_back({
                        var->name.value,
                        std::string(str->value.data, str->value.size),
                        str->location,
                    });
                }

                // Record `export const foo = obj.method(...)` / `export local foo = obj.method(...)`
                if (local->isExported)
                {
                    tryCollectMemberCall(var->name.value, val, exportedCalls);
                }
                else if (const auto* tbl = val->as<Luau::AstExprTable>())
                {
                    collectTableExports(tbl, localTableCandidates[var]);
                }
            }
        }
        else if (const auto* assign = stat->as<Luau::AstStatAssign>())
        {
            for (size_t i = 0; i < assign->vars.size && i < assign->values.size; ++i)
            {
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
                    collectTableExports(tbl, exportedCalls);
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
            }
        }
        else if (const auto* alias = stat->as<Luau::AstStatTypeAlias>())
        {
            typeAliases.push_back(alias);
        }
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
    w.raw("]}");

    return w.out;
}

} // namespace rogrid_luau
