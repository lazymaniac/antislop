use std::mem;

pub(crate) fn local_calendar(milliseconds: i64) -> Option<libc::tm> {
    let seconds = milliseconds.div_euclid(1000) as libc::time_t;
    let mut calendar = mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: localtime_r writes to a valid tm buffer and reads the supplied timestamp.
    if unsafe { libc::localtime_r(&seconds, calendar.as_mut_ptr()) }.is_null() {
        return None;
    }
    // SAFETY: a successful localtime_r initialized the entire tm structure.
    Some(unsafe { calendar.assume_init() })
}

pub(crate) fn local_datetime(milliseconds: i64) -> Option<String> {
    let calendar = local_calendar(milliseconds)?;
    Some(format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        calendar.tm_year + 1900,
        calendar.tm_mon + 1,
        calendar.tm_mday,
        calendar.tm_hour,
        calendar.tm_min,
        calendar.tm_sec
    ))
}
