//! How much current a supply may have to carry, from the parts that feed or guard it.

/// The most that common regulators give, by the start of their names, in amperes.
const REGULATORS: [(&str, f64); 74] = [
    ("AMS1117", 1.0),
    ("LM1117", 0.8),
    ("LD1117", 0.8),
    ("TLV1117", 0.8),
    ("NCP1117", 1.0),
    ("AZ1117", 1.0),
    ("AP7361", 1.0),
    ("AP2112", 0.6),
    ("AP2114", 1.0),
    ("AP7333", 0.3),
    ("AP2204", 0.15),
    ("AP2210", 0.3),
    ("MCP1700", 0.25),
    ("MCP1702", 0.25),
    ("MCP1703", 0.25),
    ("MCP1825", 0.5),
    ("MCP1826", 1.0),
    ("MIC5205", 0.15),
    ("MIC5219", 0.5),
    ("MIC5504", 0.3),
    ("MIC29302", 3.0),
    ("XC6206", 0.2),
    ("XC6220", 1.0),
    ("XC6210", 0.7),
    ("ME6211", 0.5),
    ("RT9013", 0.5),
    ("RT9193", 0.3),
    ("RT9080", 0.6),
    ("HT7333", 0.25),
    ("HT7533", 0.1),
    ("LP5907", 0.25),
    ("LP2985", 0.15),
    ("LP3985", 0.15),
    ("SPX3819", 0.5),
    ("TLV702", 0.3),
    ("TLV755", 0.5),
    ("TLV757", 1.0),
    ("TPS7A20", 0.3),
    ("TPS736", 0.4),
    ("TPS745", 0.5),
    ("TPS782", 0.15),
    ("TPS79", 0.2),
    ("ADP150", 0.15),
    ("LT3042", 0.2),
    ("LT3045", 0.5),
    ("78L", 0.1),
    ("78M", 0.5),
    ("LM7805", 1.0),
    ("L7805", 1.5),
    ("L7812", 1.5),
    ("LM317", 1.5),
    ("LM2596", 3.0),
    ("LM2576", 3.0),
    ("LM2675", 1.0),
    ("MP1584", 3.0),
    ("MP2307", 3.0),
    ("MP2315", 3.0),
    ("MP2338", 3.0),
    ("TPS54331", 3.0),
    ("TPS5430", 3.0),
    ("TPS54302", 3.0),
    ("TPS563200", 3.0),
    ("TPS563201", 3.0),
    ("TPS562200", 2.0),
    ("TPS62130", 3.0),
    ("TPS62203", 0.3),
    ("TPS62177", 0.5),
    ("AP63203", 2.0),
    ("AP63205", 2.0),
    ("AP3429", 2.0),
    ("SY8089", 2.0),
    ("SY8088", 1.0),
    ("TLV62569", 2.0),
    ("RT8059", 1.0),
];

/// What a regulator can give at most.
pub fn of_regulator(value: &str) -> Option<f64> {
    let value = value.to_uppercase();
    REGULATORS.iter().find(|(name, _)| value.contains(name)).map(|r| r.1)
}

/// The rating of a fuse, from values such as `500mA`, `2A 32V` or `Polyfuse 1.1A`.
pub fn of_fuse(value: &str) -> Option<f64> {
    let value = value.to_uppercase();
    value
        .split(|c: char| c.is_whitespace() || matches!(c, '/' | '_' | ',' | '-' | '(' | ')'))
        .find_map(|word| {
            let number = word.strip_suffix('A')?;
            let (number, scale) = number.strip_suffix('M').map_or((number, 1.0), |n| (n, 1000.0));
            let amps = number.parse::<f64>().ok()? / scale;
            (0.01..=100.0).contains(&amps).then_some(amps)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ratings() {
        assert_eq!(of_fuse("500mA"), Some(0.5));
        assert_eq!(of_fuse("2A 32V"), Some(2.0));
        assert_eq!(of_fuse("Polyfuse 1.1A"), Some(1.1));
        assert_eq!(of_fuse("MF-R"), None);
        assert_eq!(of_regulator("AMS1117-3.3"), Some(1.0));
        assert_eq!(of_regulator("STM32"), None);
    }
}
