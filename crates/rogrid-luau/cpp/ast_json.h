#pragma once

#include "Luau/Parser.h"

#include <string>

namespace rogrid_luau
{

/// Serializes an entire `Luau::ParseResult` (line count, hot comments, syntax errors,
/// and the full Luau AST with dense lexical `AstLocal` IDs) into compact JSON.
std::string serializeParseResultJson(const Luau::ParseResult& result);

} // namespace rogrid_luau
