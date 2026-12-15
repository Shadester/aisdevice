#pragma once
#include "driver/i2c_master.h"
#include "lvgl.h"

// Starts a task that rotates the display from the QMI8658 accelerometer and calls map_relayout().
void orient_start(lv_display_t *disp, i2c_master_bus_handle_t bus);

// Debug (GET /rotate): hold rotation 0..3 and ignore the accelerometer; -1 goes back to the accelerometer.
void orient_force(int rot);
