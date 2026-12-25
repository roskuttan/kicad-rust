//! A supply that makes one voltage out of a higher one.

use super::Ready;
use super::chips::{BUCK, Buck, LINEAR, Linear};
use super::draw::Drawing;
use super::values::{divider, rating, text};
use ecad_schematic::Shape;

/// What is asked about a supply. Volts, amperes and degrees Celsius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Supply {
    /// The lowest and the highest input.
    pub input: (f64, f64),
    pub output: f64,
    /// The most that is drawn from it all the time.
    pub current: f64,
    /// The warmest air around the board, inside its case.
    pub ambient: f64,
}

/// What a chip should not get hotter than. The makers allow more only for a short time.
const HOTTEST: f64 = 125.0;

/// Works out a supply: a linear regulator if that stays cool, as it is small and quiet, else a
/// switching one. The error says in words what does not fit.
pub fn supply(ask: Supply) -> Result<Ready, String> {
    let Supply { input: (low, high), output, current, ambient } = ask;
    let all = [low, high, output, current, ambient];
    if all.iter().any(|v| !v.is_finite()) || low <= 0.0 || output <= 0.0 || current <= 0.0 {
        return Err("the voltages and the current must be more than zero".into());
    }
    if low > high {
        return Err("the lowest input is above the highest".into());
    }
    if ambient > 85.0 || ambient < -40.0 {
        return Err("the chips known here work from -40 to 85 °C".into());
    }
    if low <= output {
        return Err(format!(
            "the input can be {low} V, which is not above {output} V: that needs a converter that \
             steps up, which is not there yet"
        ));
    }
    let mut why_not = String::new();
    for chip in LINEAR.iter().filter(|c| (c.volts - output).abs() < 1e-6) {
        match linear(chip, ask) {
            Ok(ready) => return Ok(ready),
            Err(why) => why_not = why,
        }
    }
    let fixed = BUCK.iter().filter(|b| b.volts.is_some_and(|v| (v - output).abs() < 1e-6));
    let chip = fixed.chain(BUCK.iter().filter(|b| b.volts.is_none())).next();
    let chip = chip.ok_or("no chip is known for this")?;
    buck(chip, ask, &why_not).map_err(|why| match why_not.is_empty() {
        true => why,
        false => format!("a linear regulator: {why_not}; a switching one: {why}"),
    })
}

fn name(output: f64) -> String {
    format!("{output} V supply")
}

fn range((low, high): (f64, f64)) -> String {
    if low == high { format!("{low} V") } else { format!("{low} to {high} V") }
}

fn chip_name(symbol: &str) -> String {
    symbol.split_once(':').map_or(symbol, |(_, name)| name).to_owned()
}

fn linear(chip: &Linear, ask: Supply) -> Result<Ready, String> {
    let Supply { input: (low, high), output, current, ambient } = ask;
    if low < chip.input.0 || high > chip.input.1 {
        return Err(format!("its input must be {}", range(chip.input)));
    }
    let lost = chip.dropout.iter().find(|(amps, _)| current <= amps + 1e-9);
    let Some((_, lost)) = lost.filter(|_| current <= chip.amps + 1e-9) else {
        return Err(format!("it gives {} at most", text(chip.amps, "A")));
    };
    let needs = output * (1.0 + chip.accuracy) + lost;
    if low < needs {
        return Err(format!("it needs {needs:.2} V at its input for this current"));
    }
    let heat = (high - output * (1.0 - chip.accuracy)) * current;
    let hot = ambient + heat * chip.thermal;
    if hot > HOTTEST {
        return Err(format!("it would turn {} into heat and reach {hot:.0} °C", text(heat, "W")));
    }

    let mut d = Drawing::default();
    let small = "Capacitor_SMD:C_0603_1608Metric";
    let capacitor = |volts: f64| {
        let rated = rating((2.0 * volts).max(10.0)).unwrap_or(50.0);
        format!("1uF {rated}V X7R")
    };
    d.wire(&[(30, 28), (54, 28)]);
    d.wire(&[(54, 30), (52, 30), (52, 28)]);
    d.wire(&[(66, 28), (86, 28)]);
    let why = "the value of the datasheet; X7R or X5R, rated for twice the voltage as ceramic \
               capacitors lose value near their limit";
    let mut put = |x, volts, role| {
        d.grounded("Device:C", (x, 28), capacitor(volts), small, role, why.into());
    };
    put(42, high, "Input capacitor");
    put(76, output, "Output capacitor");
    d.part(
        chip.symbol,
        (60, 30),
        chip_name(chip.symbol),
        "Package_TO_SOT_SMD:SOT-23-5",
        "Regulator",
        format!(
            "up to {} of heat, so {hot:.0} °C in air of {ambient} °C; needs {needs:.2} V or more \
             at its input ({})",
            text(heat, "W"),
            chip.source
        ),
    );
    d.ground((60, 36));
    d.ground_flag = vec![(42, 35), (36, 35)];
    d.ports.push(("VIN", Shape::Input, (30, 28), false));
    d.ports.push(("VOUT", Shape::Output, (86, 28), true));

    let check = vec![format!(
        "The heat is worked out with {} K/W, the value of the datasheet for a small board without \
         a heat sink. Copper at the ground pin helps.",
        chip.thermal
    )];
    let summary = format!(
        "{output} V, {} from {}, linear: small and quiet, {:.0}% efficient at the highest input",
        text(current, "A"),
        range(ask.input),
        100.0 * output / high
    );
    Ok(Ready::new(name(output), summary, check, d, (30, 46)))
}

/// Inductors that all makers have.
const INDUCTORS: [f64; 5] = [2.2e-6, 3.3e-6, 4.7e-6, 6.8e-6, 10e-6];

fn buck(chip: &Buck, ask: Supply, why_not: &str) -> Result<Ready, String> {
    let Supply { input: (low, high), output, current, ambient } = ask;
    if low < chip.input.0 || high > chip.input.1 {
        return Err(format!("its input must be {}", range(chip.input)));
    }
    if current > chip.amps + 1e-9 {
        return Err(format!("it gives {} at most", text(chip.amps, "A")));
    }
    let (first, last) = (chip.rows.first(), chip.rows.last());
    let (Some(first), Some(last)) = (first, last) else { return Err("no values".into()) };
    if output < first.volts - 1e-6 || output > last.volts + 1e-6 {
        return Err(format!(
            "its datasheet has values for {} to {} V only",
            first.volts, last.volts
        ));
    }
    let on = output / high / chip.hertz;
    if on < chip.on_time {
        return Err(format!(
            "from {high} V its switch would have to be on for {:.0} ns only, and it cannot do less \
             than {:.0} ns",
            on * 1e9,
            chip.on_time * 1e9
        ));
    }
    // The upper switch when warm, about 1.5 times what it is when cold, and 0.1 ohm of the coil.
    let needs = output + current * (1.5 * chip.upper_switch + 0.1);
    if low < needs {
        return Err(format!("it needs about {needs:.2} V at its input for this current"));
    }

    let row = chip.rows.iter().find(|r| output <= r.volts + 1e-6).unwrap_or(last);
    let ripple = |henries: f64| output * (high - output) / (high * henries * chip.hertz);
    // The datasheet wants half of the largest current at most.
    let most = 0.5 * chip.amps;
    let henries = match chip.volts {
        Some(_) => row.henries,
        None => {
            let fits = |l: &&f64| **l >= row.henries * 0.999 && ripple(**l) <= most;
            INDUCTORS.iter().find(fits).copied().unwrap_or(10e-6)
        }
    };
    let ripple = ripple(henries);
    let peak = current + ripple / 2.0;
    if peak > chip.peak {
        return Err(format!(
            "the current in its coil would reach {peak:.1} A, and it may stop at {} A",
            chip.peak
        ));
    }

    let mut d = Drawing::default();
    let is_fixed = row.lower == 0.0;
    let out = if is_fixed { 94 } else { 122 };
    d.wire(&[(12, 28), (42, 28)]);
    d.wire(&[(42, 32), (40, 32), (40, 28)]);
    d.wire(&[(58, 28), (79, 28)]);
    d.wire(&[(58, 30), (65, 30)]);
    d.wire(&[(71, 30), (71, 28)]);
    d.wire(&[(85, 28), (out + 36, 28)]);
    let at_input = rating(1.5 * high).ok_or("no capacitor is rated for this input")?;
    let large = |volts: f64| match volts > 16.0 {
        true => "Capacitor_SMD:C_1206_3216Metric",
        false => "Capacitor_SMD:C_0805_2012Metric",
    };
    d.grounded(
        "Device:C",
        (22, 28),
        format!("10uF {at_input}V X7R"),
        large(at_input),
        "Input capacitor",
        format!(
            "the value of the datasheet; rated for 1.5 times the input, and for {} of ripple",
            text(current / 2.0, "A")
        ),
    );
    let switching = if why_not.is_empty() {
        String::new()
    } else {
        format!("switching, as with a linear one {why_not}; ")
    };
    d.part(
        chip.symbol,
        (50, 30),
        chip_name(chip.symbol),
        "Package_TO_SOT_SMD:TSOT-23-6",
        "Regulator",
        format!("{switching}{} ({})", text(chip.hertz, "Hz"), chip.source),
    );
    d.ground((50, 36));
    d.part(
        "Device:C",
        (68, 30),
        "100nF 16V X7R".into(),
        "Capacitor_SMD:C_0603_1608Metric",
        "Boost capacitor",
        "drives the upper switch, the value of the datasheet".into(),
    )
    .lies = true;
    let share = 100.0 * ripple / chip.amps;
    d.part(
        "Device:L",
        (82, 28),
        text(henries, "H"),
        "Inductor_SMD:L_Coilcraft_XxL4020",
        "Inductor",
        format!(
            "ripple {} at {high} V, {share:.0}% of {} A, and {peak:.2} A at the peak",
            text(ripple, "A"),
            chip.amps
        ),
    )
    .lies = true;
    let at_output = rating(2.0 * output).ok_or("no capacitor is rated for this output")?;
    for x in [out, out + 16] {
        d.grounded(
            "Device:C",
            (x, 28),
            format!("22uF {at_output}V X5R"),
            large(at_output),
            "Output capacitor",
            "two of them in the datasheet; rated for twice the output, as they lose value near \
             their limit"
                .into(),
        );
    }
    d.flag((out + 27, 28));
    d.ground_flag = vec![(22, 35), (15, 35)];
    d.ports.push(("VIN", Shape::Input, (12, 28), false));
    d.ports.push(("VOUT", Shape::Output, (out + 36, 28), true));

    let (lowest, usual, highest) = chip.feedback;
    let bounds = if is_fixed {
        d.wire(&[(58, 32), (59, 32), (59, 40), (out - 4, 40), (out - 4, 28)]);
        (lowest, highest)
    } else {
        let resistor = "Resistor_SMD:R_0603_1608Metric";
        let (upper, lower) = divider(output / usual - 1.0, row.lower);
        let bounds = (
            lowest * (1.0 + upper * 0.99 / (lower * 1.01)),
            highest * (1.0 + upper * 1.01 / (lower * 0.99)),
        );
        let really = usual * (1.0 + upper / lower);
        d.wire(&[(58, 32), (59, 32), (59, 37), (90, 37)]);
        d.wire(&[(90, 34), (90, 38)]);
        d.wire(&[(106, 34), (106, 37), (90, 37)]);
        d.part(
            "Device:R",
            (90, 31),
            format!("{} 1%", text(upper, "")),
            resistor,
            "Upper divider resistor",
            format!("{really:.3} V, as the chip holds the middle at {usual} V"),
        );
        d.grounded(
            "Device:R",
            (90, 38),
            format!("{} 1%", text(lower, "")),
            resistor,
            "Lower divider resistor",
            format!("near the {} of the datasheet", text(row.lower, "")),
        );
        d.part(
            "Device:C",
            (106, 31),
            format!("{} 50V C0G", text(row.forward, "F")),
            "Capacitor_SMD:C_0603_1608Metric",
            "Feed-forward capacitor",
            "answers faster when the load changes, the value of the datasheet".into(),
        );
        bounds
    };

    let power = output * current;
    let heat = (HOTTEST - ambient) / chip.thermal;
    let mut check = vec![
        format!(
            "Inductor: choose one for {:.1} A or more all the time that does not saturate at \
             {peak:.2} A, with less than 100 mohm, and take its footprint. The one here is only a \
             usual size.",
            1.35 * current
        ),
        format!(
            "Heat: the chip stays below {HOTTEST} °C if it loses less than {}. That needs {:.0}% \
             efficiency: look at the curves in the datasheet.",
            text(heat, "W"),
            100.0 * power / (power + heat)
        ),
        "Place the input capacitor right at the chip and keep the wire to the inductor short."
            .to_owned(),
    ];
    if on < 1.25 * chip.on_time {
        check.push(format!(
            "At {high} V the switch is on for {:.0} ns, close to its shortest time of {:.0} ns.",
            on * 1e9,
            chip.on_time * 1e9
        ));
    }
    if share > 50.0 {
        check.push(format!(
            "The ripple in the inductor is above the 50% that the datasheet wants, even with {}.",
            text(henries, "H")
        ));
    }
    if low < needs + 1.0 {
        check.push(
            "The lowest input is close to the output. The datasheet does not say how close it may \
             be: try it."
                .to_owned(),
        );
    }
    if (row.volts - output).abs() > 1e-6 {
        check.push(format!(
            "The datasheet has no values for {output} V. Those here are worked out from its \
             formulas and its values for {} V.",
            row.volts
        ));
    }
    let summary = format!(
        "{output} V ({:.2} to {:.2} V), {} from {}, switching",
        bounds.0,
        bounds.1,
        text(current, "A"),
        range(ask.input)
    );
    Ok(Ready::new(name(output), summary, check, d, (12, 54)))
}
