#pragma once

#include <stddef.h>
#include <stdint.h>

#ifndef __cplusplus
#include <stdbool.h>
#endif

#ifdef __cplusplus
extern "C" {
#endif

typedef struct RoGridLuauPosition {
    uint32_t line;
    uint32_t column;
} RoGridLuauPosition;

typedef struct RoGridLuauSpan {
    RoGridLuauPosition begin;
    RoGridLuauPosition end;
} RoGridLuauSpan;

typedef struct RoGridLuauHotComment {
    bool header;
    RoGridLuauSpan span;
    const char* content_ptr;
    size_t content_len;
} RoGridLuauHotComment;

typedef struct RoGridLuauError {
    RoGridLuauSpan span;
    const char* message_ptr;
    size_t message_len;
} RoGridLuauError;

typedef enum RoGridLuauStatKind {
    ROGRID_LUAU_STAT_LOCAL = 0,
    ROGRID_LUAU_STAT_LOCAL_FUNCTION = 1,
    ROGRID_LUAU_STAT_FUNCTION = 2,
    ROGRID_LUAU_STAT_TYPE_ALIAS = 3,
    ROGRID_LUAU_STAT_TYPE_FUNCTION = 4,
    ROGRID_LUAU_STAT_RETURN = 5,
    ROGRID_LUAU_STAT_EXPR = 6,
    ROGRID_LUAU_STAT_ASSIGN = 7,
    ROGRID_LUAU_STAT_OTHER = 8,
} RoGridLuauStatKind;

typedef struct RoGridLuauTopLevelStat {
    RoGridLuauStatKind kind;
    RoGridLuauSpan span;
    bool exported;
    bool is_const;
    const char* name_ptr;
    size_t name_len;
} RoGridLuauTopLevelStat;

typedef struct RoGridLuauRequireCall {
    RoGridLuauSpan call_span;
    RoGridLuauSpan arg_span;
    const char* target_ptr;
    size_t target_len;
} RoGridLuauRequireCall;

typedef struct RoGridLuauParseResult {
    void* owner;
    size_t lines;

    const RoGridLuauHotComment* hot_comments;
    size_t hot_comments_len;

    const RoGridLuauError* errors;
    size_t errors_len;

    const RoGridLuauTopLevelStat* stats;
    size_t stats_len;

    const RoGridLuauRequireCall* require_calls;
    size_t require_calls_len;

    const char* details_json_ptr;
    size_t details_json_len;
} RoGridLuauParseResult;

bool rogrid_luau_set_bool_flag(const char* name_ptr, size_t name_len, bool value);

RoGridLuauParseResult* rogrid_luau_parse(const char* source_ptr, size_t source_len, bool capture_comments);

void rogrid_luau_parse_result_free(RoGridLuauParseResult* result);

#ifdef __cplusplus
}
#endif
