//! Keep stored settings, calculations and live telemetry in separate fields.
use crate::{
    firmware::{Firmware, Section},
    telemetry::{self, MemoryClocks},
};
use serde_json::{Value, json};

fn stored(section: Section) -> (Value, Option<String>) {
    match Firmware::detect().and_then(|fw| fw.settings(Some(section))) {
        Ok(settings) => (json!(settings.sections.get(&section)), None),
        Err(e) => (Value::Null, Some(e.to_string())),
    }
}

fn timing_group(key: &str) -> &'static str {
    match key {
        "tCL" | "tRCD WR" | "tRCD RD" | "tRP" | "tRAS" => "primary",
        "Trfc1" | "Trfc2" | "Trfcsb" | "Tref" => "refresh",
        "Trdrdsc_L" | "Trdrdsc" | "Trdrdsd" | "TrdrdDd" | "Twrwrsc_L" | "Twrwrsc" | "Twrwrsd"
        | "TwrwrDd" | "Twrrd" | "Trdwr" => "turnaround",
        "Trc" | "Twr" | "Trtp" | "Trrd_L" | "Trrd_S" | "Tfaw" | "Twtr_L" | "Twtr_S" | "Tccd_L"
        | "Tccd_L_Wr" | "Tccd_L_Wr2" => "other_timings",
        _ => "configuration",
    }
}

fn group_timings(memory: Value) -> Value {
    let Value::Object(settings) = memory else {
        return Value::Null;
    };
    let mut groups = json!({});
    for (name, value) in settings {
        groups[timing_group(&name)][name] = value;
    }
    groups
}

/// Group decoded memory fields without interpreting automatic selectors as trained values.
pub fn timings() -> Value {
    let (memory, error) = stored(Section::Memory);
    json!({"stored":group_timings(memory),"firmware_error":error,
           "trained":null,"trained_status":"no_verified_decoder"})
}

fn clock_report(memory: &Value, live: MemoryClocks) -> Value {
    let rate = memory["Memory MT/s"].as_u64().filter(|n| *n > 0);
    let mut report = json!({
        "configured":{"memory_mts":memory["Memory MT/s"],"fclk":memory["FCLK"],
                      "uclk_div1_mode":memory["UCLK DIV1 MODE"]},
        "nominal_mclk_mhz":rate.map(|n| n as f64/2.),
        "live":live,
        "ratios":null,
    });
    if let MemoryClocks::Experimental {
        fclk_mhz,
        uclk_mhz,
        mclk_mhz,
    } = live
    {
        let ratio = |a: f32, b: f32| (f64::from(a) / f64::from(b) * 10000.).round() / 10000.;
        report["ratios"] = json!({
            "uclk_to_mclk":ratio(uclk_mhz,mclk_mhz),
            "fclk_to_mclk":ratio(fclk_mhz,mclk_mhz),
            "fclk_to_uclk":ratio(fclk_mhz,uclk_mhz)
        });
    }
    report
}

/// Calculate nominal DDR clock from the configured rate and ratios only from a live table.
pub fn fabric() -> Value {
    let (memory, error) = stored(Section::Memory);
    let mut report = clock_report(&memory, telemetry::memory_clocks());
    report["firmware_error"] = json!(error);
    report
}

/// Report PBO configuration and only the metrics supported by the existing SMU decoder.
pub fn pbo() -> Value {
    let (settings, error) = stored(Section::Pbo);
    let smu = telemetry::smu();
    json!({
        "stored":settings,"firmware_error":error,
        "smu_status":smu["status"],"table_version":smu["table_version"].as_str().or(smu["version"].as_str()),
        "live":{"ppt_w":smu["ppt_w"],"socket_power_w":smu["socket_power_w"],
                "tdc_a":null,"edc_a":null},
        "limit_status":"no_verified_decoder","utilization_pct":null
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keep_auto_and_unknown_fields() {
        let groups = group_timings(json!({"tCL":30,"Trfc1":"Auto","new option":7}));
        assert_eq!(groups["primary"]["tCL"], 30);
        assert_eq!(groups["refresh"]["Trfc1"], "Auto");
        assert_eq!(groups["configuration"]["new option"], 7);
        assert!(group_timings(Value::Null).is_null());
    }

    #[test]
    fn nominal_never_supplies_live_ratios() {
        let report = clock_report(
            &json!({"Memory MT/s":6000,"FCLK":"Auto"}),
            MemoryClocks::Unavailable,
        );
        assert_eq!(report["nominal_mclk_mhz"], 3000.);
        assert!(report["ratios"].is_null());
        assert_eq!(report["live"]["status"], "unavailable");
        let report = clock_report(
            &json!({"Memory MT/s":"Auto"}),
            MemoryClocks::Experimental {
                fclk_mhz: 2000.,
                uclk_mhz: 1500.,
                mclk_mhz: 3000.,
            },
        );
        assert!(report["nominal_mclk_mhz"].is_null());
        assert_eq!(report["ratios"]["uclk_to_mclk"], 0.5);
        assert_eq!(report["ratios"]["fclk_to_mclk"], 0.6667);
        assert_eq!(report["ratios"]["fclk_to_uclk"], 1.3333);
        let missing = clock_report(&Value::Null, MemoryClocks::PermissionDenied);
        assert!(missing["nominal_mclk_mhz"].is_null());
        assert_eq!(missing["live"]["status"], "permission_denied");
    }
}
