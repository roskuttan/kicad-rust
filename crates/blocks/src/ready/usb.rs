//! Power, and data if wanted, from a USB-C connector, without power delivery.

use super::Ready;
use super::draw::Drawing;
use ecad_schematic::Shape;

/// What is asked about a USB-C input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsbC {
    /// Whether D+ and D- are used too.
    pub data: bool,
}

pub fn usb_c(ask: UsbC) -> Ready {
    let mut d = Drawing::default();
    let small = "Resistor_SMD:R_0603_1608Metric";
    // Down from the middle of the connector to its lower CC pin and to its ground.
    let (symbol, value, footprint, cc, ground) = match ask.data {
        true => (
            "Connector:USB_C_Receptacle_USB2.0_16P",
            "USB-C 16P",
            "Connector_USB:USB_C_Receptacle_GCT_USB4105-xx-A_16P_TopMnt_Horizontal",
            -8,
            18,
        ),
        false => (
            "Connector:USB_C_Receptacle_PowerOnly_6P",
            "USB-C 6P",
            "Connector_USB:USB_C_Receptacle_GCT_USB4135-GF-A_6P_TopMnt_Horizontal",
            4,
            14,
        ),
    };
    let top = 30;
    let y = if ask.data { top + 12 } else { top + 6 };
    let why = if ask.data { "power and USB 2.0" } else { "power only, no data pins" };
    d.part(symbol, (40, y), value.into(), footprint, "Connector", why.into());
    d.wire(&[(34, y + ground), (40, y + ground), (40, y + ground + 2)]);
    d.ground((40, y + ground + 2));

    let why = "tells the source that a device is there. Each CC pin needs its own, and 10% or \
               better to tell 1.5 A and 3 A sources apart (ST AN5225, table 6)";
    let resistor = |d: &mut Drawing, x, from: i32, to| {
        d.wire(&[(52, from), (x, from), (x, to)]);
        d.grounded("Device:R", (x, to), "5.1k 1%".into(), small, "CC resistor", why.into());
    };
    let to = y + cc + 2;
    resistor(&mut d, 64, to, to);
    resistor(&mut d, 77, to - 2, to);

    d.wire(&[(52, top), (57, top)]);
    let why = "takes the jump away that comes when a live cable is plugged in: without it 5 V jumps to more \
               than 7 V for some microseconds, and most 5 V chips bear 6 V. It loses 0.24 V at 0.5 A";
    let at = (60, top);
    let role = "Resistor against the jump";
    d.part("Device:R", at, "0.47 1%".into(), "Resistor_SMD:R_1206_3216Metric", role, why.into())
        .lies = true;
    d.wire(&[(63, top), (102, top)]);
    d.part(
        "Device:C",
        (92, top + 3),
        "4.7uF 16V X5R".into(),
        "Capacitor_SMD:C_0805_2012Metric",
        "VBUS capacitor",
        "large enough to take the jump away together with the resistor, and small enough for USB, which \
         limits what a device may have on VBUS when it is plugged in"
            .into(),
    );
    d.wire(&[(92, top + 6), (92, top + 8)]);
    d.ground((92, top + 8));
    d.ground_flag = vec![(34, y + ground), (24, y + ground)];
    d.flag((82, top));
    d.ports.push(("VBUS", Shape::Output, (102, top), true));

    if ask.data {
        // Both rows of the connector have the data pins, as it can be plugged in either way.
        d.wire(&[(52, y - 2), (54, y - 2), (54, y), (52, y)]);
        d.wire(&[(52, y + 2), (54, y + 2), (54, y + 4), (52, y + 4)]);
        d.wire(&[(54, y), (58, y), (58, y + 16), (68, y + 16)]);
        d.wire(&[(54, y + 2), (56, y + 2), (56, y + 18), (68, y + 18)]);
        d.part(
            "Power_Protection:USBLC6-2SC6",
            (72, y + 16),
            "USBLC6-2SC6".into(),
            "Package_TO_SOT_SMD:SOT-23-6",
            "ESD protection",
            "keeps static from fingers and plugs away from the data pins of the chip; place it \
             right at the connector"
                .into(),
        );
        d.ground((72, y + 22));
        d.wire(&[(72, y + 12), (72, y + 8), (86, y + 8), (86, top)]);
        d.wire(&[(76, y + 16), (102, y + 16)]);
        d.wire(&[(76, y + 18), (102, y + 18)]);
        d.ports.push(("USB_D-", Shape::Bidirectional, (102, y + 16), true));
        d.ports.push(("USB_D+", Shape::Bidirectional, (102, y + 18), true));
        d.crosses = vec![(52, y + 10), (52, y + 12)];
    }

    let mut check = vec![
        "How much current the source gives: 500 mA is usual for USB 2.0. The CC pins say if it is \
         1.5 A or 3 A, but nothing here measures them."
            .to_owned(),
        "The capacitors of all that hangs on VBUS count together. 10 uF is the limit that is \
         widely used; look it up in the USB-C specification, table VBUS Sink Characteristics."
            .to_owned(),
        "The resistor in VBUS gets too warm from 0.7 A on. For more take a switch for hot plugging that \
         starts slowly instead, and look at the jump in the simulation."
            .to_owned(),
        "The shield is joined with ground. Some designs put a resistor and a capacitor between."
            .to_owned(),
        "The footprint is that of one maker. Choose the one of the connector you buy.".to_owned(),
    ];
    if ask.data {
        check.push(
            "Route D+ and D- as a pair of 90 ohm. Some chips want resistors in series: see the \
             datasheet of yours."
                .to_owned(),
        );
    }
    let summary = match ask.data {
        true => "USB-C input: 5 V and USB 2.0 data, no power delivery",
        false => "USB-C input: 5 V only, no power delivery",
    };
    let words = (30, y + ground + 10);
    Ready::new("USB-C input".into(), summary.into(), check, d, words)
}
