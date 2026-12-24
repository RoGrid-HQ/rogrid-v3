#pragma once

#include "Luau/Parser.h"

#include <cstdint>
#include <vector>

namespace rogrid_luau
{

/// Serializes an entire `Luau::ParseResult` (line count, hot comments, syntax errors,
/// and the full Luau AST with dense lexical `AstLocal` IDs) into a compact little-endian
/// binary buffer for decoding in Rust.
std::vector<uint8_t> serializeParseResultBin(const Luau::ParseResult& result);

} // namespace rogrid_luau
