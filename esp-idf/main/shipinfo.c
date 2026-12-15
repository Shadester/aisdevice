#include "shipinfo.h"
#include <ctype.h>
#include <stdbool.h>
#include <stdio.h>
#include <string.h>

const uint32_t ship_cat_color[SHIP_CATS] = {0x00796B, 0xC62828, 0x1565C0, 0xEF6C00, 0x8E24AA, 0x6D4C41, 0x455A64, 0xF9A825, 0x757575};
const char *const ship_cat_name[SHIP_CATS] = {"Cargo",   "Tanker",        "Passenger",    "High-speed craft", "Sailing & pleasure",
                                              "Fishing", "Military & law", "Tug & service", "Other / unknown"};

int ship_cat(int t)
{
    if (t >= 70 && t < 80) return 0;
    if (t >= 80 && t < 90) return 1;
    if (t >= 60 && t < 70) return 2;
    if (t >= 40 && t < 50) return 3;
    if (t == 36 || t == 37) return 4;
    if (t == 30) return 5;
    if (t == 35 || t == 55) return 6;
    if ((t >= 31 && t <= 34) || (t >= 50 && t <= 54) || t == 58 || t == 59) return 7;
    return 8;  // other, and not yet known (the type arrives with the static data)
}

const char *ship_type_name(int t)
{
    switch (t) {
    case 30: return "Fishing";
    case 31: case 32: return "Towing";
    case 33: return "Dredger";
    case 34: return "Diving ops";
    case 35: return "Military";
    case 36: return "Sailing";
    case 37: return "Pleasure craft";
    case 50: return "Pilot";
    case 51: return "Search & rescue";
    case 52: return "Tug";
    case 53: return "Port tender";
    case 54: return "Anti-pollution";
    case 55: return "Law enforcement";
    case 58: return "Medical";
    }
    if (t >= 40 && t < 50) return "High-speed craft";
    if (t >= 60 && t < 70) return "Passenger";
    if (t >= 70 && t < 80) return "Cargo";
    if (t >= 80 && t < 90) return "Tanker";
    return t ? "Other" : "";
}

const char *ship_nav_name(int n)
{
    static const char *const names[] = {"Under way", "At anchor", "Not under command", "Restricted manoeuvre", "Constrained by draught",
                                        "Moored", "Aground", "Fishing", "Under sail"};
    return n >= 0 && n < 9 ? names[n] : "";
}

static bool is_locode(const char *s)  // "US OAK"
{
    return strlen(s) == 6 && s[2] == ' ' && isupper((unsigned char)s[0]) && isupper((unsigned char)s[1]) &&
           (isupper((unsigned char)s[3]) || isdigit((unsigned char)s[3])) && isupper((unsigned char)s[4]) && isupper((unsigned char)s[5]);
}

void ship_dest_pretty(const char *raw, char *out, size_t n)
{
    char tmp[24], left[24] = "";
    snprintf(tmp, sizeof(tmp), "%s", raw);
    char *hash = strchr(tmp, '#');  // trailing flags such as "US OAK #T"
    if (hash) *hash = 0;
    for (int i = (int)strlen(tmp) - 1; i >= 0 && tmp[i] == ' '; i--) tmp[i] = 0;
    const char *in = tmp, *right = tmp, *gt = strrchr(tmp, '>');
    if (gt) {
        right = gt + 1;
        snprintf(left, sizeof(left), "%.*s", (int)(gt - in) < 23 ? (int)(gt - in) : 23, in);
        for (int i = (int)strlen(left) - 1; i >= 0 && (left[i] == '=' || left[i] == ' '); i--) left[i] = 0;
    }
    while (*right == ' ') right++;
    const char *l = left;
    while (*l == ' ') l++;
    bool junk = false;  // "US^0VDF" style left parts are not worth showing
    for (const char *c = l; *c; c++) junk |= !isalnum((unsigned char)*c) && *c != ' ';
    if (!*right) out[0] = 0;
    else if (is_locode(l) && is_locode(right))
        l[0] == right[0] && l[1] == right[1] ? snprintf(out, n, "%.3s -> %.3s", l + 3, right + 3) : snprintf(out, n, "%s -> %s", l, right);
    else if (*l && !junk) snprintf(out, n, "%s -> %s", l, right);
    else if (is_locode(right)) snprintf(out, n, "-> %.3s (%.2s)", right + 3, right);
    else snprintf(out, n, "-> %s", right);
}
