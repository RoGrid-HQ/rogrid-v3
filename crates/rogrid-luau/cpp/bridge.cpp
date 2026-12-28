#include "bridge.h"
#include "ast_bin.h"

#include "Luau/Allocator.h"
#include "Luau/Ast.h"
#include "Luau/Common.h"
#include "Luau/ParseOptions.h"
#include "Luau/Parser.h"

#include <cstdint>
#include <cstring>
#include <memory>
#include <vector>

namespace
{

struct OwnedParseResult
{
    RoGridLuauParseResult ffi{};
    std::vector<uint8_t> data;
};

} // namespace

extern "C" bool rogrid_luau_set_bool_flag(const char* name_ptr, size_t name_len, bool value)
{
    try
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
    catch (...)
    {
        return false;
    }
}

extern "C" RoGridLuauParseResult* rogrid_luau_parse(const char* source_ptr, size_t source_len, bool capture_comments)
{
    try
    {
        auto owned = std::make_unique<OwnedParseResult>();
        owned->ffi.owner = owned.get();

        const char* safePtr = source_ptr ? source_ptr : "";
        Luau::Allocator allocator;
        Luau::AstNameTable names(allocator);

        Luau::ParseOptions options;
        options.captureComments = capture_comments;
        options.storeCstData = true; // Explicit pack locations need the closing parenthesis.

        Luau::ParseResult result = Luau::Parser::parse(safePtr, source_len, names, allocator, options);

        owned->data = rogrid_luau::serializeParseResultBin(result);
        owned->ffi.data_ptr = owned->data.empty() ? nullptr : owned->data.data();
        owned->ffi.data_len = owned->data.size();

        return &owned.release()->ffi;
    }
    catch (...)
    {
        return nullptr;
    }
}

extern "C" void rogrid_luau_parse_result_free(RoGridLuauParseResult* result)
{
    try
    {
        if (!result)
            return;

        auto* owned = static_cast<OwnedParseResult*>(result->owner);
        delete owned;
    }
    catch (...)
    {
        // Never allow C++ exceptions to unwind across the extern "C" boundary.
    }
}
