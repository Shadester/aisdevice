#pragma once
// Shared between web.c, web_maint.c and web_debug.c.
#include <stdbool.h>
#include "esp_http_server.h"

bool web_authed(httpd_req_t *r);  // checks header X-Token; sends 401 and returns false on a bad token
void web_maint_register(httpd_handle_t srv);  // /screenshot, /ota
void web_debug_register(httpd_handle_t srv);  // /select, /view, /page, /filter
