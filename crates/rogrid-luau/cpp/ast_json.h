#pragma once

#include "Luau/Ast.h"

#include <string>

namespace rogrid_luau
{

/// Extracts the constant string argument if `expr` is a direct `require("...")` call.
const Luau::AstExprConstantString* tryExtractRequireTarget(const Luau::AstExpr* expr);

/// Serializes top-level require bindings, type aliases, and exported method calls
/// from a parsed Luau block into compact JSON for deserialization in Rust.
std::string serializeModuleDetailsJson(const Luau::AstStatBlock* root);

} // namespace rogrid_luau
