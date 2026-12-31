//! Windows civil time, without changing the process or machine time zone.
// https://learn.microsoft.com/windows/win32/api/timezoneapi/nf-timezoneapi-systemtimetotzspecificlocaltimeex
// https://learn.microsoft.com/windows/win32/api/timezoneapi/ns-timezoneapi-dynamic_time_zone_information
#[repr(C)]
#[derive(Default, Copy, Clone)]
pub(crate) struct Date {
    pub year: u16,
    pub month: u16,
    pub weekday: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub millis: u16,
}

#[repr(C)]
struct Zone {
    bias: i32,
    standard_name: [u16; 32],
    standard: Date,
    standard_bias: i32,
    daylight_name: [u16; 32],
    daylight: Date,
    daylight_bias: i32,
    key: [u16; 128],
    disabled: u8,
}

#[link(name = "kernel32", kind = "raw-dylib")]
unsafe extern "system" {
    fn SystemTimeToTzSpecificLocalTimeEx(
        zone: *const Zone,
        utc: *const Date,
        local: *mut Date,
    ) -> i32;
}
fn convert(utc: Date, zone: Option<&Zone>) -> Option<Date> {
    let mut local = Date::default();
    let zone = zone.map_or(std::ptr::null(), std::ptr::from_ref);
    // SAFETY: SYSTEMTIME and optional DYNAMIC_TIME_ZONE_INFORMATION are C-layout,
    // borrowed for this synchronous call. A null zone selects the Windows rules.
    let ok = unsafe { SystemTimeToTzSpecificLocalTimeEx(zone, &utc, &mut local) };
    (ok != 0).then_some(local)
}
pub(crate) fn local(utc: Date) -> Option<Date> {
    convert(utc, None)
}

#[test]
fn ui_3_f7_rollover_spring_gap_and_autumn_fold() {
    // Explicit UTC-5 test zone with DST at 02:00 on the second March / first November Sundays.
    // Dynamic conversions require a Windows rule key, including when the
    // transition dates are supplied. Never set the host time zone.
    let mut key = [0u16; 128];
    for (dest, src) in key.iter_mut().zip("Eastern Standard Time".encode_utf16()) {
        *dest = src;
    }
    let zone = Zone {
        bias: 300,
        standard_name: [0; 32],
        standard: Date {
            month: 11,
            day: 1,
            hour: 2,
            ..Default::default()
        },
        standard_bias: 0,
        daylight_name: [0; 32],
        daylight: Date {
            month: 3,
            day: 2,
            hour: 2,
            ..Default::default()
        },
        daylight_bias: -60,
        key,
        disabled: 0,
    };
    for ((month, day, hour, minute), want) in [
        ((1, 1, 1, 0), (2023, 12, 31, 20, 0)),
        ((3, 10, 6, 59), (2024, 3, 10, 1, 59)),
        ((3, 10, 7, 0), (2024, 3, 10, 3, 0)),
        ((11, 3, 5, 59), (2024, 11, 3, 1, 59)),
        ((11, 3, 6, 0), (2024, 11, 3, 1, 0)),
    ] {
        let local = convert(
            Date {
                year: 2024,
                month,
                day,
                hour,
                minute,
                ..Default::default()
            },
            Some(&zone),
        )
        .unwrap_or_else(|| {
            panic!(
                "conversion {month}/{day} {}",
                std::io::Error::last_os_error()
            )
        });
        assert_eq!(
            (local.year, local.month, local.day, local.hour, local.minute),
            want
        );
    }
    assert!(convert(Date::default(), Some(&zone)).is_none());
}
