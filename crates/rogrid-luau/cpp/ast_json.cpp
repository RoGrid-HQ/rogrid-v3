#include "ast_json.h"

#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <iomanip>
#include <locale>
#include <sstream>
#include <string>
#include <unordered_map>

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

    void string(const std::string& s)
    {
        string(s.data(), s.size());
    }

    void boolean(bool b)
    {
        out.append(b ? "true" : "false");
    }

    void uint64(uint64_t v)
    {
        out.append(std::to_string(v));
    }

    void uint32(uint32_t v)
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
        if (v == 0.0)
        {
            out.append("0");
            return;
        }
        std::ostringstream ss;
        ss.imbue(std::locale::classic());
        ss << std::setprecision(17) << v;
        out.append(ss.str());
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

class AstSerializer
{
public:
    explicit AstSerializer(JsonWriter& writer)
        : w(writer)
    {
    }

    void writeParseResult(const Luau::ParseResult& result)
    {
        w.raw("{\"lines\":");
        w.uint64(static_cast<uint64_t>(result.lines));

        w.raw(",\"hot_comments\":[");
        for (size_t i = 0; i < result.hotcomments.size(); ++i)
        {
            if (i > 0)
                w.raw(",");
            const Luau::HotComment& hc = result.hotcomments[i];
            w.raw("{\"header\":");
            w.boolean(hc.header);
            w.raw(",\"content\":");
            w.string(hc.content);
            w.raw(",\"span\":");
            w.span(hc.location);
            w.raw("}");
        }

        w.raw("],\"errors\":[");
        for (size_t i = 0; i < result.errors.size(); ++i)
        {
            if (i > 0)
                w.raw(",");
            const Luau::ParseError& err = result.errors[i];
            w.raw("{\"message\":");
            w.string(err.getMessage());
            w.raw(",\"span\":");
            w.span(err.getLocation());
            w.raw("}");
        }

        w.raw("],\"root\":");
        writeBlock(result.root);
        w.raw("}");
    }

private:
    JsonWriter& w;
    std::unordered_map<const Luau::AstLocal*, uint32_t> localIds;

    uint32_t idForLocal(const Luau::AstLocal* local)
    {
        auto it = localIds.find(local);
        if (it != localIds.end())
            return it->second;
        uint32_t next = static_cast<uint32_t>(localIds.size());
        localIds.emplace(local, next);
        return next;
    }

    void writeLocalBinding(const Luau::AstLocal* local)
    {
        if (!local)
        {
            w.raw("{\"id\":0,\"name\":\"\",\"is_const\":false,\"is_exported\":false,\"annotation\":null,\"span\":");
            w.span(Luau::Location());
            w.raw("}");
            return;
        }
        w.raw("{\"id\":");
        w.uint32(idForLocal(local));
        w.raw(",\"name\":");
        w.string(local->name.value);
        w.raw(",\"is_const\":");
        w.boolean(local->isConst);
        w.raw(",\"is_exported\":");
        w.boolean(local->isExported);
        w.raw(",\"annotation\":");
        if (local->annotation)
            writeType(local->annotation);
        else
            w.raw("null");
        w.raw(",\"span\":");
        w.span(local->location);
        w.raw("}");
    }

    void writeBlock(const Luau::AstStatBlock* block)
    {
        if (!block)
        {
            w.raw("{\"body\":[],\"span\":");
            w.span(Luau::Location());
            w.raw("}");
            return;
        }
        w.raw("{\"body\":[");
        for (size_t i = 0; i < block->body.size; ++i)
        {
            if (i > 0)
                w.raw(",");
            writeStat(block->body.data[i]);
        }
        w.raw("],\"span\":");
        w.span(block->location);
        w.raw("}");
    }

    void writeFunctionData(const Luau::AstExprFunction* fn)
    {
        w.raw("{\"params\":[");
        for (size_t i = 0; i < fn->args.size; ++i)
        {
            if (i > 0)
                w.raw(",");
            writeLocalBinding(fn->args.data[i]);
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
                    writeType(pack->typeList.types.data[i]);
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
                w.raw("{\"kind\":\"unsupported\",\"span\":");
                w.span(fn->returnAnnotation->location);
                w.raw("}");
            }
        }
        w.raw("],\"is_vararg\":");
        w.boolean(fn->vararg);
        w.raw(",\"body\":");
        writeBlock(fn->body);
        w.raw(",\"span\":");
        w.span(fn->location);
        w.raw("}");
    }

    void writeStat(const Luau::AstStat* stat)
    {
        if (!stat)
        {
            w.raw("{\"kind\":\"other\",\"span\":");
            w.span(Luau::Location());
            w.raw("}");
            return;
        }

        if (const auto* local = stat->as<Luau::AstStatLocal>())
        {
            w.raw("{\"kind\":\"local\",\"vars\":[");
            for (size_t i = 0; i < local->vars.size; ++i)
            {
                if (i > 0)
                    w.raw(",");
                writeLocalBinding(local->vars.data[i]);
            }
            w.raw("],\"values\":[");
            for (size_t i = 0; i < local->values.size; ++i)
            {
                if (i > 0)
                    w.raw(",");
                writeExpr(local->values.data[i]);
            }
            w.raw("],\"is_const\":");
            w.boolean(local->isConst);
            w.raw(",\"is_exported\":");
            w.boolean(local->isExported);
            w.raw(",\"span\":");
            w.span(local->location);
            w.raw("}");
            return;
        }

        if (const auto* localFn = stat->as<Luau::AstStatLocalFunction>())
        {
            w.raw("{\"kind\":\"local_function\",\"name\":");
            writeLocalBinding(localFn->name);
            w.raw(",\"func\":");
            if (localFn->func)
                writeFunctionData(localFn->func);
            else
                w.raw("{\"params\":[],\"return_types\":[],\"is_vararg\":false,\"body\":{\"body\":[],\"span\":{\"begin\":{\"line\":0,\"column\":0},\"end\":{\"line\":0,\"column\":0}}},\"span\":{\"begin\":{\"line\":0,\"column\":0},\"end\":{\"line\":0,\"column\":0}}}");
            w.raw(",\"is_const\":");
            w.boolean(localFn->isConst);
            w.raw(",\"span\":");
            w.span(localFn->location);
            w.raw("}");
            return;
        }

        if (const auto* fn = stat->as<Luau::AstStatFunction>())
        {
            w.raw("{\"kind\":\"function\",\"name\":");
            writeExpr(fn->name);
            w.raw(",\"func\":");
            if (fn->func)
                writeFunctionData(fn->func);
            else
                w.raw("{\"params\":[],\"return_types\":[],\"is_vararg\":false,\"body\":{\"body\":[],\"span\":{\"begin\":{\"line\":0,\"column\":0},\"end\":{\"line\":0,\"column\":0}}},\"span\":{\"begin\":{\"line\":0,\"column\":0},\"end\":{\"line\":0,\"column\":0}}}");
            w.raw(",\"span\":");
            w.span(fn->location);
            w.raw("}");
            return;
        }

        if (const auto* assign = stat->as<Luau::AstStatAssign>())
        {
            w.raw("{\"kind\":\"assign\",\"vars\":[");
            for (size_t i = 0; i < assign->vars.size; ++i)
            {
                if (i > 0)
                    w.raw(",");
                writeExpr(assign->vars.data[i]);
            }
            w.raw("],\"values\":[");
            for (size_t i = 0; i < assign->values.size; ++i)
            {
                if (i > 0)
                    w.raw(",");
                writeExpr(assign->values.data[i]);
            }
            w.raw("],\"span\":");
            w.span(assign->location);
            w.raw("}");
            return;
        }

        if (const auto* comp = stat->as<Luau::AstStatCompoundAssign>())
        {
            w.raw("{\"kind\":\"compound_assign\",\"var\":");
            writeExpr(comp->var);
            w.raw(",\"value\":");
            writeExpr(comp->value);
            w.raw(",\"span\":");
            w.span(comp->location);
            w.raw("}");
            return;
        }

        if (const auto* ret = stat->as<Luau::AstStatReturn>())
        {
            w.raw("{\"kind\":\"return\",\"values\":[");
            for (size_t i = 0; i < ret->list.size; ++i)
            {
                if (i > 0)
                    w.raw(",");
                writeExpr(ret->list.data[i]);
            }
            w.raw("],\"span\":");
            w.span(ret->location);
            w.raw("}");
            return;
        }

        if (const auto* exprStat = stat->as<Luau::AstStatExpr>())
        {
            w.raw("{\"kind\":\"expr\",\"expr\":");
            writeExpr(exprStat->expr);
            w.raw(",\"span\":");
            w.span(exprStat->location);
            w.raw("}");
            return;
        }

        if (const auto* alias = stat->as<Luau::AstStatTypeAlias>())
        {
            w.raw("{\"kind\":\"type_alias\",\"name\":");
            w.string(alias->name.value);
            w.raw(",\"exported\":");
            w.boolean(alias->exported);
            w.raw(",\"has_generics\":");
            w.boolean(alias->generics.size > 0 || alias->genericPacks.size > 0);
            w.raw(",\"ty\":");
            writeType(alias->type);
            w.raw(",\"span\":");
            w.span(alias->location);
            w.raw("}");
            return;
        }

        if (const auto* typeFn = stat->as<Luau::AstStatTypeFunction>())
        {
            w.raw("{\"kind\":\"type_function\",\"name\":");
            w.string(typeFn->name.value);
            w.raw(",\"exported\":");
            w.boolean(typeFn->exported);
            w.raw(",\"body\":");
            if (typeFn->body)
                writeFunctionData(typeFn->body);
            else
                w.raw("null");
            w.raw(",\"span\":");
            w.span(typeFn->location);
            w.raw("}");
            return;
        }

        if (const auto* ifStat = stat->as<Luau::AstStatIf>())
        {
            w.raw("{\"kind\":\"if\",\"condition\":");
            writeExpr(ifStat->condition);
            w.raw(",\"condition_local\":");
            if (ifStat->conditionLocal)
                writeLocalBinding(ifStat->conditionLocal);
            else
                w.raw("null");
            w.raw(",\"then_body\":");
            writeBlock(ifStat->thenbody);
            w.raw(",\"else_body\":");
            if (ifStat->elsebody)
                writeStat(ifStat->elsebody);
            else
                w.raw("null");
            w.raw(",\"span\":");
            w.span(ifStat->location);
            w.raw("}");
            return;
        }

        if (const auto* whileStat = stat->as<Luau::AstStatWhile>())
        {
            w.raw("{\"kind\":\"while\",\"condition\":");
            writeExpr(whileStat->condition);
            w.raw(",\"condition_local\":");
            if (whileStat->conditionLocal)
                writeLocalBinding(whileStat->conditionLocal);
            else
                w.raw("null");
            w.raw(",\"body\":");
            writeBlock(whileStat->body);
            w.raw(",\"span\":");
            w.span(whileStat->location);
            w.raw("}");
            return;
        }

        if (const auto* repeatStat = stat->as<Luau::AstStatRepeat>())
        {
            w.raw("{\"kind\":\"repeat\",\"body\":");
            writeBlock(repeatStat->body);
            w.raw(",\"condition\":");
            writeExpr(repeatStat->condition);
            w.raw(",\"span\":");
            w.span(repeatStat->location);
            w.raw("}");
            return;
        }

        if (const auto* forStat = stat->as<Luau::AstStatFor>())
        {
            w.raw("{\"kind\":\"for\",\"var\":");
            writeLocalBinding(forStat->var);
            w.raw(",\"from\":");
            writeExpr(forStat->from);
            w.raw(",\"to\":");
            writeExpr(forStat->to);
            w.raw(",\"step\":");
            if (forStat->step)
                writeExpr(forStat->step);
            else
                w.raw("null");
            w.raw(",\"body\":");
            writeBlock(forStat->body);
            w.raw(",\"span\":");
            w.span(forStat->location);
            w.raw("}");
            return;
        }

        if (const auto* forIn = stat->as<Luau::AstStatForIn>())
        {
            w.raw("{\"kind\":\"for_in\",\"vars\":[");
            for (size_t i = 0; i < forIn->vars.size; ++i)
            {
                if (i > 0)
                    w.raw(",");
                writeLocalBinding(forIn->vars.data[i]);
            }
            w.raw("],\"values\":[");
            for (size_t i = 0; i < forIn->values.size; ++i)
            {
                if (i > 0)
                    w.raw(",");
                writeExpr(forIn->values.data[i]);
            }
            w.raw("],\"body\":");
            writeBlock(forIn->body);
            w.raw(",\"span\":");
            w.span(forIn->location);
            w.raw("}");
            return;
        }

        if (const auto* block = stat->as<Luau::AstStatBlock>())
        {
            w.raw("{\"kind\":\"block\",\"block\":");
            writeBlock(block);
            w.raw("}");
            return;
        }

        if (const auto* tryCatch = stat->as<Luau::AstStatTryCatch>())
        {
            w.raw("{\"kind\":\"try_catch\",\"try_body\":");
            writeBlock(tryCatch->tryBody);
            w.raw(",\"catch_var\":");
            if (tryCatch->catchVar)
                writeLocalBinding(tryCatch->catchVar);
            else
                w.raw("null");
            w.raw(",\"catch_body\":");
            writeBlock(tryCatch->catchBody);
            w.raw(",\"span\":");
            w.span(tryCatch->location);
            w.raw("}");
            return;
        }

        w.raw("{\"kind\":\"other\",\"span\":");
        w.span(stat->location);
        w.raw("}");
    }

    void writeExpr(const Luau::AstExpr* expr)
    {
        if (!expr)
        {
            w.raw("{\"kind\":\"other\",\"span\":");
            w.span(Luau::Location());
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

        if (const auto* n = expr->as<Luau::AstExprConstantNumber>())
        {
            w.raw("{\"kind\":\"number\",\"value\":");
            w.number(n->value);
            w.raw(",\"span\":");
            w.span(n->location);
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

        if (const auto* loc = expr->as<Luau::AstExprLocal>())
        {
            if (!loc->local)
            {
                w.raw("{\"kind\":\"other\",\"span\":");
                w.span(loc->location);
                w.raw("}");
                return;
            }
            w.raw("{\"kind\":\"local\",\"id\":");
            w.uint32(idForLocal(loc->local));
            w.raw(",\"name\":");
            w.string(loc->local->name.value);
            w.raw(",\"span\":");
            w.span(loc->location);
            w.raw("}");
            return;
        }

        if (const auto* glob = expr->as<Luau::AstExprGlobal>())
        {
            w.raw("{\"kind\":\"global\",\"name\":");
            w.string(glob->name.value);
            w.raw(",\"span\":");
            w.span(glob->location);
            w.raw("}");
            return;
        }

        if (const auto* grp = expr->as<Luau::AstExprGroup>())
        {
            w.raw("{\"kind\":\"group\",\"expr\":");
            writeExpr(grp->expr);
            w.raw(",\"span\":");
            w.span(grp->location);
            w.raw("}");
            return;
        }

        if (const auto* un = expr->as<Luau::AstExprUnary>())
        {
            w.raw("{\"kind\":\"unary\",\"op\":");
            switch (un->op)
            {
            case Luau::AstExprUnary::Op::Not:
                w.raw("\"not\"");
                break;
            case Luau::AstExprUnary::Op::Minus:
                w.raw("\"minus\"");
                break;
            case Luau::AstExprUnary::Op::Len:
                w.raw("\"len\"");
                break;
            }
            w.raw(",\"expr\":");
            writeExpr(un->expr);
            w.raw(",\"span\":");
            w.span(un->location);
            w.raw("}");
            return;
        }

        if (const auto* bin = expr->as<Luau::AstExprBinary>())
        {
            w.raw("{\"kind\":\"binary\",\"left\":");
            writeExpr(bin->left);
            w.raw(",\"right\":");
            writeExpr(bin->right);
            w.raw(",\"span\":");
            w.span(bin->location);
            w.raw("}");
            return;
        }

        if (const auto* idx = expr->as<Luau::AstExprIndexName>())
        {
            w.raw("{\"kind\":\"index_name\",\"expr\":");
            writeExpr(idx->expr);
            w.raw(",\"index\":");
            w.string(idx->index.value);
            w.raw(",\"span\":");
            w.span(idx->location);
            w.raw("}");
            return;
        }

        if (const auto* idx = expr->as<Luau::AstExprIndexExpr>())
        {
            w.raw("{\"kind\":\"index_expr\",\"expr\":");
            writeExpr(idx->expr);
            w.raw(",\"index\":");
            writeExpr(idx->index);
            w.raw(",\"span\":");
            w.span(idx->location);
            w.raw("}");
            return;
        }

        if (const auto* call = expr->as<Luau::AstExprCall>())
        {
            w.raw("{\"kind\":\"call\",\"func\":");
            writeExpr(call->func);
            w.raw(",\"args\":[");
            for (size_t i = 0; i < call->args.size; ++i)
            {
                if (i > 0)
                    w.raw(",");
                writeExpr(call->args.data[i]);
            }
            w.raw("],\"is_self\":");
            w.boolean(call->self);
            w.raw(",\"span\":");
            w.span(call->location);
            w.raw("}");
            return;
        }

        if (const auto* fn = expr->as<Luau::AstExprFunction>())
        {
            w.raw("{\"kind\":\"function\",\"func\":");
            writeFunctionData(fn);
            w.raw("}");
            return;
        }

        if (const auto* tbl = expr->as<Luau::AstExprTable>())
        {
            w.raw("{\"kind\":\"table\",\"items\":[");
            for (size_t i = 0; i < tbl->items.size; ++i)
            {
                if (i > 0)
                    w.raw(",");
                const Luau::AstExprTable::Item& item = tbl->items.data[i];
                w.raw("{\"kind\":");
                switch (item.kind)
                {
                case Luau::AstExprTable::Item::Kind::List:
                    w.raw("\"list\"");
                    break;
                case Luau::AstExprTable::Item::Kind::Record:
                    w.raw("\"record\"");
                    break;
                case Luau::AstExprTable::Item::Kind::General:
                    w.raw("\"general\"");
                    break;
                }
                w.raw(",\"key\":");
                if (item.key)
                    writeExpr(item.key);
                else
                    w.raw("null");
                w.raw(",\"value\":");
                writeExpr(item.value);
                w.raw(",\"span\":");
                if (item.value)
                    w.span(item.value->location);
                else if (item.key)
                    w.span(item.key->location);
                else
                    w.span(tbl->location);
                w.raw("}");
            }
            w.raw("],\"span\":");
            w.span(tbl->location);
            w.raw("}");
            return;
        }

        if (const auto* ta = expr->as<Luau::AstExprTypeAssertion>())
        {
            w.raw("{\"kind\":\"type_assertion\",\"expr\":");
            writeExpr(ta->expr);
            w.raw(",\"ty\":");
            writeType(ta->annotation);
            w.raw(",\"span\":");
            w.span(ta->location);
            w.raw("}");
            return;
        }

        if (const auto* ife = expr->as<Luau::AstExprIfElse>())
        {
            w.raw("{\"kind\":\"if_else\",\"condition\":");
            writeExpr(ife->condition);
            w.raw(",\"condition_local\":");
            if (ife->conditionLocal)
                writeLocalBinding(ife->conditionLocal);
            else
                w.raw("null");
            w.raw(",\"then_expr\":");
            writeExpr(ife->trueExpr);
            w.raw(",\"else_expr\":");
            if (ife->falseExpr)
                writeExpr(ife->falseExpr);
            else
                w.raw("null");
            w.raw(",\"span\":");
            w.span(ife->location);
            w.raw("}");
            return;
        }

        if (const auto* interp = expr->as<Luau::AstExprInterpString>())
        {
            w.raw("{\"kind\":\"interp_string\",\"expressions\":[");
            for (size_t i = 0; i < interp->expressions.size; ++i)
            {
                if (i > 0)
                    w.raw(",");
                writeExpr(interp->expressions.data[i]);
            }
            w.raw("],\"span\":");
            w.span(interp->location);
            w.raw("}");
            return;
        }

        if (const auto* inst = expr->as<Luau::AstExprInstantiate>())
        {
            w.raw("{\"kind\":\"instantiate\",\"expr\":");
            writeExpr(inst->expr);
            w.raw(",\"span\":");
            w.span(inst->location);
            w.raw("}");
            return;
        }

        w.raw("{\"kind\":\"other\",\"span\":");
        w.span(expr->location);
        w.raw("}");
    }

    void writeType(const Luau::AstType* ty)
    {
        if (!ty)
        {
            w.raw("{\"kind\":\"unknown\"}");
            return;
        }

        if (const auto* group = ty->as<Luau::AstTypeGroup>())
        {
            writeType(group->type);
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
                writeType(param.type);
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
                writeType(un->types.data[i]);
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
                writeType(inter->types.data[i]);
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
                writeType(prop.type);
                w.raw(",\"span\":");
                w.span(prop.location);
                w.raw("}");
            }
            w.raw("],\"indexer\":");
            if (tbl->indexer)
            {
                w.raw("{\"key\":");
                writeType(tbl->indexer->indexType);
                w.raw(",\"value\":");
                writeType(tbl->indexer->resultType);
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
};

} // namespace

std::string serializeParseResultJson(const Luau::ParseResult& result)
{
    JsonWriter writer;
    AstSerializer serializer(writer);
    serializer.writeParseResult(result);
    return writer.out;
}

} // namespace rogrid_luau
