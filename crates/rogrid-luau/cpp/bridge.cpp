#include "bridge.h"
#include "ast_json.h"

#include "Luau/Allocator.h"
#include "Luau/Ast.h"
#include "Luau/Common.h"
#include "Luau/ParseOptions.h"
#include "Luau/Parser.h"

#include <cstring>
#include <string>

namespace
{

struct OwnedParseResult
{
    RoGridLuauParseResult ffi{};
    std::string json;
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

    owned->json = rogrid_luau::serializeParseResultJson(result);
    owned->ffi.json_ptr = owned->json.data();
    owned->ffi.json_len = owned->json.size();

    return &owned->ffi;
}

extern "C" void rogrid_luau_parse_result_free(RoGridLuauParseResult* result)
{
    if (!result)
        return;

    auto* owned = static_cast<OwnedParseResult*>(result->owner);
    delete owned;
}
