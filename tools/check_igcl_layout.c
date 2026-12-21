/* Checks the numbers in src/igcl.rs's layout test against Intel's header (github.com/intel/drivers.gpu.control-library):
 *     cc -fsyntax-only -I <the repository>/include tools/check_igcl_layout.c
 * It compiles only when every size and offset matches. */
#include <stddef.h>
#include <stdint.h>
#include <stdbool.h>
#include "igcl_api.h"
#define SIZE(t, n) _Static_assert(sizeof(t) == n, #t)
#define AT(t, f, n) _Static_assert(offsetof(t, f) == n, #t "." #f)
SIZE(ctl_init_args_t, 36);
SIZE(ctl_oc_telemetry_item_t, 24);
SIZE(ctl_psu_info_t, 56);
SIZE(ctl_device_adapter_properties_t, 320);
AT(ctl_device_adapter_properties_t, pci_vendor_id, 64);
AT(ctl_device_adapter_properties_t, adapter_bdf, 200);
SIZE(ctl_power_telemetry_t, 1024);
AT(ctl_power_telemetry_t, gpuCurrentTemperature, 104);
AT(ctl_power_telemetry_t, gpuPowerLimited, 200);
AT(ctl_power_telemetry_t, vramCurrentClockFrequency, 256);
AT(ctl_power_telemetry_t, vramCurrentTemperature, 352);
AT(ctl_power_telemetry_t, totalCardEnergyCounter, 384);
AT(ctl_power_telemetry_t, fanSpeed, 688);
_Static_assert(CTL_UNITS_VOLTAGE_VOLTS == 3 && CTL_UNITS_ANGULAR_SPEED_RPM == 9 && CTL_DATA_TYPE_DOUBLE == 9 && CTL_DATA_TYPE_FLOAT == 8, "enums");
