#pragma once
#include <stdlib.h>
#include "esp_heap_caps.h"
#include "esp_log.h"

// PSRAM allocation for buffers the firmware cannot run without: fail loudly at boot with a message instead of a null
// pointer crash later.
static inline void *mem_psram(size_t n, const char *what)
{
    void *p = heap_caps_malloc(n, MALLOC_CAP_SPIRAM);
    if (!p) {
        ESP_LOGE("mem", "out of PSRAM allocating %u bytes for %s", (unsigned)n, what);
        abort();
    }
    return p;
}

static inline void *mem_psram_zero(size_t n, const char *what)
{
    void *p = mem_psram(n, what);
    __builtin_memset(p, 0, n);
    return p;
}
