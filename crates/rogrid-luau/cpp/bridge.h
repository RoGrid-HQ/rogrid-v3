#pragma once

#include <stddef.h>
#include <stdint.h>

#ifndef __cplusplus
#include <stdbool.h>
#endif

#ifdef __cplusplus
extern "C" {
#endif

typedef struct RoGridLuauParseResult {
    void* owner;
    const char* json_ptr;
    size_t json_len;
} RoGridLuauParseResult;

bool rogrid_luau_set_bool_flag(const char* name_ptr, size_t name_len, bool value);

RoGridLuauParseResult* rogrid_luau_parse(const char* source_ptr, size_t source_len, bool capture_comments);

void rogrid_luau_parse_result_free(RoGridLuauParseResult* result);

#ifdef __cplusplus
}
#endif
