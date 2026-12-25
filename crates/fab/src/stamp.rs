use std::time::{SystemTime, UNIX_EPOCH};

/// The program and the time written into every file.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Stamp {
    pub program: String,
    pub version: String,
    /// `2026-12-25T10:30:00`, in UTC.
    pub time: String,
}

impl Stamp {
    pub fn now() -> Stamp {
        let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        Stamp::at(since.as_secs())
    }

    /// `seconds` since the start of 1970.
    pub fn at(seconds: u64) -> Stamp {
        let (days, second) = (seconds / 86_400, seconds % 86_400);
        // Years start in March here, so that the leap day comes last.
        let days = days + 719_468;
        let era = days / 146_097;
        let day = days % 146_097;
        let year = (day - day / 1_460 + day / 36_524 - day / 146_096) / 365;
        let day = day - (365 * year + year / 4 - year / 100);
        let month = (5 * day + 2) / 153;
        let day = day - (153 * month + 2) / 5 + 1;
        let month = if month < 10 { month + 3 } else { month - 9 };
        let year = era * 400 + year + u64::from(month <= 2);
        Stamp {
            program: "ecad".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            time: format!(
                "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}",
                second / 3600,
                second / 60 % 60,
                second % 60
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Stamp;

    #[test]
    fn dates() {
        assert_eq!(Stamp::at(0).time, "1970-01-01T00:00:00");
        assert_eq!(Stamp::at(951_782_399).time, "2000-02-28T23:59:59");
        assert_eq!(Stamp::at(951_782_400).time, "2000-02-29T00:00:00");
        assert_eq!(Stamp::at(1_798_194_600).time, "2026-12-25T10:30:00");
    }
}
