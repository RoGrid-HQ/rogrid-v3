#pragma once

#include "Luau/Ast.h"

#include <string>

namespace rogrid_luau
{

/// Serializes top-level require bindings, type aliases, and exported method calls
/// from a parsed Luau block into compact JSON for deserialization in Rust.
std::string serializeModuleDetailsJson(const Luau::AstStatBlock* root);

} // namespace rogrid_luau
