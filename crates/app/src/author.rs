//! Who uses the app, and what time it is there.

/// The name of the user as the system knows it. A browser does not tell.
#[cfg(unix)]
pub fn system_name() -> String {
    let words = |text: *const libc::c_char| {
        // SAFETY: the system's strings end with a zero, and they are copied before anything else asks for a user.
        let text = (!text.is_null()).then(|| unsafe { std::ffi::CStr::from_ptr(text) }.to_string_lossy().into_owned());
        text.unwrap_or_default()
    };
    // SAFETY: only called on the main thread. What it returns is read right away.
    let Some(user) = (unsafe { libc::getpwuid(libc::getuid()).as_ref() }) else { return std::env::var("USER").unwrap_or_default() };
    // After the first comma come things like the number of the office.
    let full = words(user.pw_gecos).split(',').next().unwrap_or_default().trim().to_string();
    if full.is_empty() { words(user.pw_name) } else { full }
}

#[cfg(target_os = "windows")]
pub fn system_name() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

#[cfg(target_family = "wasm")]
pub fn system_name() -> String {
    String::new()
}

/// How far ahead of UTC the clocks here are at a time, in seconds.
#[cfg(unix)]
pub fn ahead(time: i64) -> i64 {
    // SAFETY: a struct of numbers and a pointer that is not used, all of which can be zero.
    let mut parts: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: both point to what they should for as long as the call takes.
    let known = unsafe { libc::localtime_r(&(time as libc::time_t), &mut parts) };
    if known.is_null() { 0 } else { parts.tm_gmtoff as i64 }
}

/// The same, but always as it is now.
#[cfg(target_os = "windows")]
pub fn ahead(_: i64) -> i64 {
    #[repr(C)]
    struct Zone {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: [u16; 8],
        standard_bias: i32,
        summer_name: [u16; 32],
        summer_date: [u16; 8],
        summer_bias: i32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTimeZoneInformation(zone: *mut Zone) -> u32;
    }
    // SAFETY: a struct of numbers, which the call fills in.
    let (kind, zone) = unsafe {
        let mut zone: Zone = std::mem::zeroed();
        (GetTimeZoneInformation(&mut zone), zone)
    };
    let more = match kind {
        1 => zone.standard_bias,
        2 => zone.summer_bias,
        _ => 0,
    };
    -60 * (zone.bias + more) as i64
}

#[cfg(target_family = "wasm")]
pub fn ahead(time: i64) -> i64 {
    let date = js_sys::Date::new(&(time as f64 * 1000.0).into());
    let minutes = date.get_timezone_offset();
    if minutes.is_finite() { -60 * minutes as i64 } else { 0 }
}
