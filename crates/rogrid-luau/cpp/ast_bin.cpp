#include "ast_bin.h"
#include "Luau/Cst.h"

#include <cstdint>
#include <cstring>
#include <string>
#include <unordered_map>
#include <vector>

namespace rogrid_luau
{

namespace
{

constexpr uint32_t BIN_MAGIC = 0x52474153; // "RGAS"
constexpr uint8_t AST_BIN_VERSION = 3;

enum StatTag : uint8_t
{
    STAT_LOCAL = 0,
    STAT_LOCAL_FUNCTION = 1,
    STAT_FUNCTION = 2,
    STAT_ASSIGN = 3,
    STAT_COMPOUND_ASSIGN = 4,
    STAT_RETURN = 5,
    STAT_EXPR = 6,
    STAT_TYPE_ALIAS = 7,
    STAT_TYPE_FUNCTION = 8,
    STAT_IF = 9,
    STAT_WHILE = 10,
    STAT_REPEAT = 11,
    STAT_FOR = 12,
    STAT_FOR_IN = 13,
    STAT_BLOCK = 14,
    STAT_TRY_CATCH = 15,
    STAT_OTHER = 16,
};

enum ExprTag : uint8_t
{
    EXPR_NIL = 0,
    EXPR_BOOL = 1,
    EXPR_NUMBER = 2,
    EXPR_STRING = 3,
    EXPR_LOCAL = 4,
    EXPR_GLOBAL = 5,
    EXPR_GROUP = 6,
    EXPR_UNARY = 7,
    EXPR_BINARY = 8,
    EXPR_INDEX_NAME = 9,
    EXPR_INDEX_EXPR = 10,
    EXPR_CALL = 11,
    EXPR_FUNCTION = 12,
    EXPR_TABLE = 13,
    EXPR_TYPE_ASSERTION = 14,
    EXPR_IF_ELSE = 15,
    EXPR_INTERP_STRING = 16,
    EXPR_INSTANTIATE = 17,
    EXPR_OTHER = 18,
    EXPR_VARARGS = 19,
};

enum TypeTag : uint8_t
{
    TYPE_NIL = 0,
    TYPE_REFERENCE = 1,
    TYPE_LITERAL_BOOL = 2,
    TYPE_LITERAL_STRING = 3,
    TYPE_UNION = 4,
    TYPE_INTERSECTION = 5,
    TYPE_TABLE = 6,
    TYPE_UNSUPPORTED = 7,
    TYPE_UNKNOWN = 8,
    TYPE_TYPEOF = 9,
    TYPE_FUNCTION = 10,
};

enum PackTag : uint8_t
{
    PACK_EXPLICIT = 0,
    PACK_VARIADIC = 1,
    PACK_GENERIC = 2,
    PACK_UNSUPPORTED = 3,
};

class BinWriter
{
public:
    std::vector<uint8_t> out;

    BinWriter()
    {
        out.reserve(4096);
    }

    void u8(uint8_t v)
    {
        out.push_back(v);
    }

    void boolean(bool b)
    {
        out.push_back(b ? 1 : 0);
    }

    void u32(uint32_t v)
    {
        out.push_back(static_cast<uint8_t>(v & 0xff));
        out.push_back(static_cast<uint8_t>((v >> 8) & 0xff));
        out.push_back(static_cast<uint8_t>((v >> 16) & 0xff));
        out.push_back(static_cast<uint8_t>((v >> 24) & 0xff));
    }

    void u64(uint64_t v)
    {
        u32(static_cast<uint32_t>(v & 0xffffffffu));
        u32(static_cast<uint32_t>((v >> 32) & 0xffffffffu));
    }

    void f64(double v)
    {
        uint64_t bits = 0;
        static_assert(sizeof(double) == sizeof(uint64_t), "expected IEEE 754 double");
        std::memcpy(&bits, &v, sizeof(bits));
        u64(bits);
    }

    void bytes(const char* data, size_t len)
    {
        u32(static_cast<uint32_t>(len));
        if (len > 0 && data)
        {
            const auto* raw = reinterpret_cast<const uint8_t*>(data);
            out.insert(out.end(), raw, raw + len);
        }
    }

    void cstr(const char* s)
    {
        if (!s)
            bytes("", 0);
        else
            bytes(s, std::strlen(s));
    }

    void str(const std::string& s)
    {
        bytes(s.data(), s.size());
    }

    void span(const Luau::Location& loc)
    {
        u32(loc.begin.line);
        u32(loc.begin.column);
        u32(loc.end.line);
        u32(loc.end.column);
    }
};

class AstSerializer
{
public:
    AstSerializer(BinWriter& writer, const Luau::CstNodeMap& cst)
        : w(writer)
        , cst(cst)
    {
    }

    void writeParseResult(const Luau::ParseResult& result)
    {
        w.u32(BIN_MAGIC);
        w.u8(AST_BIN_VERSION);
        w.u64(static_cast<uint64_t>(result.lines));

        w.u32(static_cast<uint32_t>(result.hotcomments.size()));
        for (const Luau::HotComment& hc : result.hotcomments)
        {
            w.boolean(hc.header);
            w.str(hc.content);
            w.span(hc.location);
        }

        w.u32(static_cast<uint32_t>(result.errors.size()));
        for (const Luau::ParseError& err : result.errors)
        {
            w.str(err.getMessage());
            w.span(err.getLocation());
        }

        writeBlock(result.root);
    }

private:
    BinWriter& w;
    const Luau::CstNodeMap& cst;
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
            w.u32(0);
            w.bytes("", 0);
            w.boolean(false);
            w.boolean(false);
            w.boolean(false);
            w.span(Luau::Location());
            return;
        }
        w.u32(idForLocal(local));
        w.cstr(local->name.value);
        w.boolean(local->isConst);
        w.boolean(local->isExported);
        if (local->annotation)
        {
            w.boolean(true);
            writeType(local->annotation);
        }
        else
        {
            w.boolean(false);
        }
        w.span(local->location);
    }

    void writeBlock(const Luau::AstStatBlock* block)
    {
        if (!block)
        {
            w.u32(0);
            w.span(Luau::Location());
            return;
        }
        w.u32(static_cast<uint32_t>(block->body.size));
        for (size_t i = 0; i < block->body.size; ++i)
            writeStat(block->body.data[i]);
        w.span(block->location);
    }

    void writeFunctionData(const Luau::AstExprFunction* fn)
    {
        if (!fn)
        {
            w.u32(0);
            w.u32(0);
            w.boolean(false);
            writeBlock(nullptr);
            w.span(Luau::Location());
            return;
        }

        w.u32(static_cast<uint32_t>(fn->args.size));
        for (size_t i = 0; i < fn->args.size; ++i)
            writeLocalBinding(fn->args.data[i]);

        if (fn->returnAnnotation)
        {
            if (const auto* pack = fn->returnAnnotation->as<Luau::AstTypePackExplicit>())
            {
                uint32_t count = static_cast<uint32_t>(pack->typeList.types.size + (pack->typeList.tailType ? 1 : 0));
                w.u32(count);
                for (size_t i = 0; i < pack->typeList.types.size; ++i)
                    writeType(pack->typeList.types.data[i]);
                if (pack->typeList.tailType)
                {
                    w.u8(TYPE_UNSUPPORTED);
                    w.span(pack->typeList.tailType->location);
                }
            }
            else
            {
                w.u32(1);
                w.u8(TYPE_UNSUPPORTED);
                w.span(fn->returnAnnotation->location);
            }
        }
        else
        {
            w.u32(0);
        }

        w.boolean(fn->vararg);
        writeBlock(fn->body);
        w.span(fn->location);
    }

    void writeStat(const Luau::AstStat* stat)
    {
        if (!stat)
        {
            w.u8(STAT_OTHER);
            w.span(Luau::Location());
            return;
        }

        if (const auto* local = stat->as<Luau::AstStatLocal>())
        {
            w.u8(STAT_LOCAL);
            w.u32(static_cast<uint32_t>(local->vars.size));
            for (size_t i = 0; i < local->vars.size; ++i)
                writeLocalBinding(local->vars.data[i]);
            w.u32(static_cast<uint32_t>(local->values.size));
            for (size_t i = 0; i < local->values.size; ++i)
                writeExpr(local->values.data[i]);
            w.boolean(local->isConst);
            w.boolean(local->isExported);
            w.span(local->location);
            return;
        }

        if (const auto* localFn = stat->as<Luau::AstStatLocalFunction>())
        {
            w.u8(STAT_LOCAL_FUNCTION);
            writeLocalBinding(localFn->name);
            writeFunctionData(localFn->func);
            w.boolean(localFn->isConst);
            w.span(localFn->location);
            return;
        }

        if (const auto* fn = stat->as<Luau::AstStatFunction>())
        {
            w.u8(STAT_FUNCTION);
            writeExpr(fn->name);
            writeFunctionData(fn->func);
            w.span(fn->location);
            return;
        }

        if (const auto* assign = stat->as<Luau::AstStatAssign>())
        {
            w.u8(STAT_ASSIGN);
            w.u32(static_cast<uint32_t>(assign->vars.size));
            for (size_t i = 0; i < assign->vars.size; ++i)
                writeExpr(assign->vars.data[i]);
            w.u32(static_cast<uint32_t>(assign->values.size));
            for (size_t i = 0; i < assign->values.size; ++i)
                writeExpr(assign->values.data[i]);
            w.span(assign->location);
            return;
        }

        if (const auto* comp = stat->as<Luau::AstStatCompoundAssign>())
        {
            w.u8(STAT_COMPOUND_ASSIGN);
            writeExpr(comp->var);
            writeExpr(comp->value);
            w.span(comp->location);
            return;
        }

        if (const auto* ret = stat->as<Luau::AstStatReturn>())
        {
            w.u8(STAT_RETURN);
            w.u32(static_cast<uint32_t>(ret->list.size));
            for (size_t i = 0; i < ret->list.size; ++i)
                writeExpr(ret->list.data[i]);
            w.span(ret->location);
            return;
        }

        if (const auto* exprStat = stat->as<Luau::AstStatExpr>())
        {
            w.u8(STAT_EXPR);
            writeExpr(exprStat->expr);
            w.span(exprStat->location);
            return;
        }

        if (const auto* alias = stat->as<Luau::AstStatTypeAlias>())
        {
            w.u8(STAT_TYPE_ALIAS);
            w.cstr(alias->name.value);
            w.boolean(alias->exported);
            writeGenerics(alias->generics, alias->genericPacks);
            writeType(alias->type);
            w.span(alias->location);
            return;
        }

        if (const auto* typeFn = stat->as<Luau::AstStatTypeFunction>())
        {
            w.u8(STAT_TYPE_FUNCTION);
            w.cstr(typeFn->name.value);
            w.boolean(typeFn->exported);
            if (typeFn->body)
            {
                w.boolean(true);
                writeFunctionData(typeFn->body);
            }
            else
            {
                w.boolean(false);
            }
            w.span(typeFn->location);
            return;
        }

        if (const auto* ifStat = stat->as<Luau::AstStatIf>())
        {
            w.u8(STAT_IF);
            writeExpr(ifStat->condition);
            if (ifStat->conditionLocal)
            {
                w.boolean(true);
                writeLocalBinding(ifStat->conditionLocal);
            }
            else
            {
                w.boolean(false);
            }
            writeBlock(ifStat->thenbody);
            if (ifStat->elsebody)
            {
                w.boolean(true);
                writeStat(ifStat->elsebody);
            }
            else
            {
                w.boolean(false);
            }
            w.span(ifStat->location);
            return;
        }

        if (const auto* whileStat = stat->as<Luau::AstStatWhile>())
        {
            w.u8(STAT_WHILE);
            writeExpr(whileStat->condition);
            if (whileStat->conditionLocal)
            {
                w.boolean(true);
                writeLocalBinding(whileStat->conditionLocal);
            }
            else
            {
                w.boolean(false);
            }
            writeBlock(whileStat->body);
            w.span(whileStat->location);
            return;
        }

        if (const auto* repeatStat = stat->as<Luau::AstStatRepeat>())
        {
            w.u8(STAT_REPEAT);
            writeBlock(repeatStat->body);
            writeExpr(repeatStat->condition);
            w.span(repeatStat->location);
            return;
        }

        if (const auto* forStat = stat->as<Luau::AstStatFor>())
        {
            w.u8(STAT_FOR);
            writeLocalBinding(forStat->var);
            writeExpr(forStat->from);
            writeExpr(forStat->to);
            if (forStat->step)
            {
                w.boolean(true);
                writeExpr(forStat->step);
            }
            else
            {
                w.boolean(false);
            }
            writeBlock(forStat->body);
            w.span(forStat->location);
            return;
        }

        if (const auto* forIn = stat->as<Luau::AstStatForIn>())
        {
            w.u8(STAT_FOR_IN);
            w.u32(static_cast<uint32_t>(forIn->vars.size));
            for (size_t i = 0; i < forIn->vars.size; ++i)
                writeLocalBinding(forIn->vars.data[i]);
            w.u32(static_cast<uint32_t>(forIn->values.size));
            for (size_t i = 0; i < forIn->values.size; ++i)
                writeExpr(forIn->values.data[i]);
            writeBlock(forIn->body);
            w.span(forIn->location);
            return;
        }

        if (const auto* block = stat->as<Luau::AstStatBlock>())
        {
            w.u8(STAT_BLOCK);
            writeBlock(block);
            return;
        }

        if (const auto* tryCatch = stat->as<Luau::AstStatTryCatch>())
        {
            w.u8(STAT_TRY_CATCH);
            writeBlock(tryCatch->tryBody);
            if (tryCatch->catchVar)
            {
                w.boolean(true);
                writeLocalBinding(tryCatch->catchVar);
            }
            else
            {
                w.boolean(false);
            }
            writeBlock(tryCatch->catchBody);
            w.span(tryCatch->location);
            return;
        }

        w.u8(STAT_OTHER);
        w.span(stat->location);
    }

    void writeExpr(const Luau::AstExpr* expr)
    {
        if (!expr)
        {
            w.u8(EXPR_OTHER);
            w.span(Luau::Location());
            return;
        }

        if (expr->is<Luau::AstExprConstantNil>())
        {
            w.u8(EXPR_NIL);
            w.span(expr->location);
            return;
        }

        if (const auto* b = expr->as<Luau::AstExprConstantBool>())
        {
            w.u8(EXPR_BOOL);
            w.boolean(b->value);
            w.span(b->location);
            return;
        }

        if (const auto* n = expr->as<Luau::AstExprConstantNumber>())
        {
            w.u8(EXPR_NUMBER);
            w.f64(n->value);
            w.span(n->location);
            return;
        }

        if (const auto* s = expr->as<Luau::AstExprConstantString>())
        {
            w.u8(EXPR_STRING);
            w.bytes(s->value.data, s->value.size);
            w.span(s->location);
            return;
        }

        if (const auto* loc = expr->as<Luau::AstExprLocal>())
        {
            if (!loc->local)
            {
                w.u8(EXPR_OTHER);
                w.span(loc->location);
                return;
            }
            w.u8(EXPR_LOCAL);
            w.u32(idForLocal(loc->local));
            w.cstr(loc->local->name.value);
            w.span(loc->location);
            return;
        }

        if (const auto* glob = expr->as<Luau::AstExprGlobal>())
        {
            w.u8(EXPR_GLOBAL);
            w.cstr(glob->name.value);
            w.span(glob->location);
            return;
        }

        if (const auto* grp = expr->as<Luau::AstExprGroup>())
        {
            w.u8(EXPR_GROUP);
            writeExpr(grp->expr);
            w.span(grp->location);
            return;
        }

        if (const auto* un = expr->as<Luau::AstExprUnary>())
        {
            w.u8(EXPR_UNARY);
            switch (un->op)
            {
            case Luau::AstExprUnary::Op::Not:
                w.u8(0);
                break;
            case Luau::AstExprUnary::Op::Minus:
                w.u8(1);
                break;
            case Luau::AstExprUnary::Op::Len:
                w.u8(2);
                break;
            }
            writeExpr(un->expr);
            w.span(un->location);
            return;
        }

        if (const auto* bin = expr->as<Luau::AstExprBinary>())
        {
            w.u8(EXPR_BINARY);
            writeExpr(bin->left);
            writeExpr(bin->right);
            w.span(bin->location);
            return;
        }

        if (const auto* idx = expr->as<Luau::AstExprIndexName>())
        {
            w.u8(EXPR_INDEX_NAME);
            writeExpr(idx->expr);
            w.cstr(idx->index.value);
            w.span(idx->location);
            return;
        }

        if (const auto* idx = expr->as<Luau::AstExprIndexExpr>())
        {
            w.u8(EXPR_INDEX_EXPR);
            writeExpr(idx->expr);
            writeExpr(idx->index);
            w.span(idx->location);
            return;
        }

        if (const auto* call = expr->as<Luau::AstExprCall>())
        {
            w.u8(EXPR_CALL);
            writeExpr(call->func);
            w.u32(static_cast<uint32_t>(call->args.size));
            for (size_t i = 0; i < call->args.size; ++i)
                writeExpr(call->args.data[i]);
            w.boolean(call->self);
            w.span(call->location);
            return;
        }

        if (const auto* fn = expr->as<Luau::AstExprFunction>())
        {
            w.u8(EXPR_FUNCTION);
            writeFunctionData(fn);
            return;
        }

        if (const auto* tbl = expr->as<Luau::AstExprTable>())
        {
            w.u8(EXPR_TABLE);
            w.u32(static_cast<uint32_t>(tbl->items.size));
            for (size_t i = 0; i < tbl->items.size; ++i)
            {
                const Luau::AstExprTable::Item& item = tbl->items.data[i];
                switch (item.kind)
                {
                case Luau::AstExprTable::Item::Kind::List:
                    w.u8(0);
                    break;
                case Luau::AstExprTable::Item::Kind::Record:
                    w.u8(1);
                    break;
                case Luau::AstExprTable::Item::Kind::General:
                    w.u8(2);
                    break;
                }
                if (item.key)
                {
                    w.boolean(true);
                    writeExpr(item.key);
                }
                else
                {
                    w.boolean(false);
                }
                writeExpr(item.value);
                if (item.value)
                    w.span(item.value->location);
                else if (item.key)
                    w.span(item.key->location);
                else
                    w.span(tbl->location);
            }
            w.span(tbl->location);
            return;
        }

        if (const auto* ta = expr->as<Luau::AstExprTypeAssertion>())
        {
            w.u8(EXPR_TYPE_ASSERTION);
            writeExpr(ta->expr);
            writeType(ta->annotation);
            w.span(ta->location);
            return;
        }

        if (const auto* ife = expr->as<Luau::AstExprIfElse>())
        {
            w.u8(EXPR_IF_ELSE);
            writeExpr(ife->condition);
            if (ife->conditionLocal)
            {
                w.boolean(true);
                writeLocalBinding(ife->conditionLocal);
            }
            else
            {
                w.boolean(false);
            }
            writeExpr(ife->trueExpr);
            if (ife->falseExpr)
            {
                w.boolean(true);
                writeExpr(ife->falseExpr);
            }
            else
            {
                w.boolean(false);
            }
            w.span(ife->location);
            return;
        }

        if (const auto* interp = expr->as<Luau::AstExprInterpString>())
        {
            w.u8(EXPR_INTERP_STRING);
            w.u32(static_cast<uint32_t>(interp->expressions.size));
            for (size_t i = 0; i < interp->expressions.size; ++i)
                writeExpr(interp->expressions.data[i]);
            w.span(interp->location);
            return;
        }

        if (const auto* inst = expr->as<Luau::AstExprInstantiate>())
        {
            w.u8(EXPR_INSTANTIATE);
            writeExpr(inst->expr);
            w.u32(static_cast<uint32_t>(inst->typeArguments.size));
            for (size_t i = 0; i < inst->typeArguments.size; ++i)
                writeType(inst->typeArguments.data[i].type);
            w.span(inst->location);
            return;
        }

        if (expr->is<Luau::AstExprVarargs>())
        {
            w.u8(EXPR_VARARGS);
            w.span(expr->location);
            return;
        }

        w.u8(EXPR_OTHER);
        w.span(expr->location);
    }

    void writeGenerics(const Luau::AstArray<Luau::AstGenericType*>& types, const Luau::AstArray<Luau::AstGenericTypePack*>& packs)
    {
        w.u32(static_cast<uint32_t>(types.size));
        for (const auto* param : types)
        {
            w.cstr(param->name.value);
            w.span(param->location);
            w.boolean(param->defaultValue != nullptr);
            if (param->defaultValue)
            {
                // Capture the outer location even when writeType strips parentheses.
                w.span(typeLocation(param->defaultValue));
                writeType(param->defaultValue);
            }
        }

        w.u32(static_cast<uint32_t>(packs.size));
        for (const auto* param : packs)
        {
            w.cstr(param->name.value);
            w.span(param->location);
            w.boolean(param->defaultValue != nullptr);
            if (param->defaultValue)
            {
                w.span(packLocation(param->defaultValue));
                writePack(param->defaultValue);
            }
        }
    }

    void writeTypeList(const Luau::AstTypeList& list)
    {
        w.u32(static_cast<uint32_t>(list.types.size));
        for (const auto* type : list.types)
            writeType(type);
        w.boolean(list.tailType != nullptr);
        if (list.tailType)
            writePack(list.tailType);
    }

    Luau::Location typeLocation(const Luau::AstType* type) const
    {
        Luau::Location loc = type->location;
        if (const auto* fn = type->as<Luau::AstTypeFunction>())
            loc.extend(packLocation(fn->returnTypes));
        return loc;
    }

    // Explicit arguments may span only '('. For a single return type the
    // parser can stop at ')' even when the inner type continues with |, & or ?.
    Luau::Location packLocation(Luau::AstTypePack* pack) const
    {
        Luau::Location loc = pack ? pack->location : Luau::Location();
        if (const auto* args = pack ? pack->as<Luau::AstTypePackExplicit>() : nullptr)
        {
            if (const auto* node = cst.find(pack); node && *node)
            {
                const auto* parens = (*node)->as<Luau::CstTypePackExplicit>();
                if (parens && parens->closeParenthesesPosition != Luau::Position::missing())
                {
                    auto end = parens->closeParenthesesPosition;
                    ++end.column;
                    if (loc.end < end)
                        loc.end = end;
                }
            }
            if (args->typeList.types.size == 1)
                loc.extend(typeLocation(args->typeList.types.data[0]));
        }
        return loc;
    }

    void writePack(Luau::AstTypePack* pack)
    {
        if (const auto* explicitPack = pack ? pack->as<Luau::AstTypePackExplicit>() : nullptr)
        {
            w.u8(PACK_EXPLICIT);
            writeTypeList(explicitPack->typeList);
        }
        else if (const auto* variadic = pack ? pack->as<Luau::AstTypePackVariadic>() : nullptr)
        {
            w.u8(PACK_VARIADIC);
            writeType(variadic->variadicType);
        }
        else if (const auto* generic = pack ? pack->as<Luau::AstTypePackGeneric>() : nullptr)
        {
            w.u8(PACK_GENERIC);
            w.cstr(generic->genericName.value);
        }
        else
            w.u8(PACK_UNSUPPORTED);
        w.span(packLocation(pack));
    }

    void writeType(const Luau::AstType* ty)
    {
        if (!ty)
        {
            w.u8(TYPE_UNKNOWN);
            return;
        }

        if (const auto* group = ty->as<Luau::AstTypeGroup>())
        {
            writeType(group->type);
            return;
        }

        if (const auto* opt = ty->as<Luau::AstTypeOptional>())
        {
            w.u8(TYPE_NIL);
            w.span(opt->location);
            return;
        }

        if (const auto* ref = ty->as<Luau::AstTypeReference>())
        {
            if (!ref->prefix.has_value() && ref->name == "nil")
            {
                w.u8(TYPE_NIL);
                w.span(ref->location);
                return;
            }

            w.u8(TYPE_REFERENCE);
            if (ref->prefix.has_value())
            {
                w.boolean(true);
                w.cstr(ref->prefix->value);
            }
            else
            {
                w.boolean(false);
            }
            w.boolean(ref->prefixLocal != nullptr);
            if (ref->prefixLocal)
                w.u32(idForLocal(ref->prefixLocal));
            w.cstr(ref->name.value);
            w.u32(static_cast<uint32_t>(ref->parameters.size));
            for (const Luau::AstTypeOrPack& param : ref->parameters)
            {
                w.boolean(param.typePack != nullptr);
                if (param.typePack)
                    writePack(param.typePack);
                else
                    writeType(param.type);
            }
            w.span(ref->location);
            return;
        }

        if (const auto* tof = ty->as<Luau::AstTypeTypeof>())
        {
            w.u8(TYPE_TYPEOF);
            writeExpr(tof->expr);
            w.span(tof->location);
            return;
        }

        if (const auto* fn = ty->as<Luau::AstTypeFunction>())
        {
            w.u8(TYPE_FUNCTION);
            writeGenerics(fn->generics, fn->genericPacks);
            writeTypeList(fn->argTypes);
            writePack(fn->returnTypes);
            w.span(typeLocation(fn));
            return;
        }

        if (const auto* sb = ty->as<Luau::AstTypeSingletonBool>())
        {
            w.u8(TYPE_LITERAL_BOOL);
            w.boolean(sb->value);
            w.span(sb->location);
            return;
        }

        if (const auto* ss = ty->as<Luau::AstTypeSingletonString>())
        {
            w.u8(TYPE_LITERAL_STRING);
            w.bytes(ss->value.data, ss->value.size);
            w.span(ss->location);
            return;
        }

        if (const auto* un = ty->as<Luau::AstTypeUnion>())
        {
            w.u8(TYPE_UNION);
            w.u32(static_cast<uint32_t>(un->types.size));
            for (size_t i = 0; i < un->types.size; ++i)
                writeType(un->types.data[i]);
            w.span(un->location);
            return;
        }

        if (const auto* inter = ty->as<Luau::AstTypeIntersection>())
        {
            w.u8(TYPE_INTERSECTION);
            w.u32(static_cast<uint32_t>(inter->types.size));
            for (size_t i = 0; i < inter->types.size; ++i)
                writeType(inter->types.data[i]);
            w.span(inter->location);
            return;
        }

        if (const auto* tbl = ty->as<Luau::AstTypeTable>())
        {
            w.u8(TYPE_TABLE);
            w.u32(static_cast<uint32_t>(tbl->props.size));
            for (size_t i = 0; i < tbl->props.size; ++i)
            {
                const Luau::AstTableProp& prop = tbl->props.data[i];
                w.cstr(prop.name.value);
                writeType(prop.type);
                w.span(prop.location);
            }
            if (tbl->indexer)
            {
                w.boolean(true);
                writeType(tbl->indexer->indexType);
                writeType(tbl->indexer->resultType);
                w.span(tbl->indexer->location);
            }
            else
            {
                w.boolean(false);
            }
            w.span(tbl->location);
            return;
        }

        w.u8(TYPE_UNSUPPORTED);
        w.span(ty->location);
    }
};

} // namespace

std::vector<uint8_t> serializeParseResultBin(const Luau::ParseResult& result)
{
    BinWriter writer;
    AstSerializer serializer(writer, result.cstNodeMap);
    serializer.writeParseResult(result);
    return writer.out;
}

} // namespace rogrid_luau
