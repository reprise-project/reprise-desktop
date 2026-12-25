use crate::taskbar::BadgeArt;
use crate::theme::Color;

const RED: Color = Color::rgb(0xC0, 0x10, 0x10);
const RIM: Color = Color::rgb(0x60, 0x00, 0x00);
const WHITE: Color = Color::rgb(0xFF, 0xFF, 0xFF);

pub(crate) static ART: BadgeArt = BadgeArt {
    height: 9,
    pad_x: 2,
    radius: 0.0,
    rim: (RIM, 0xFF),
    fill: [RED, RED],
    sheen: (WHITE, 0),
    ink: WHITE,
};

#[cfg(test)]
mod tests {
    use crate::blue::Variant;
    use crate::interface::Interface;
    use crate::interfaces::{blue_theme, theme_with};
    use crate::taskbar::BadgeArt;
    use crate::theme::Theme;

    use crate::pins::fnv;

    fn looks() -> Vec<(String, Theme, &'static BadgeArt)> {
        let styled = |t: &Theme| t.look.style().and_then(|s| s.task_badge).unwrap();
        let mut v = vec![("classic".to_string(), Theme::default(), &super::ART)];
        for b in Variant::ALL {
            let t = blue_theme(b);
            let p = styled(&t);
            v.push((format!("blue {b:?}"), t, p));
        }
        for mode in [crate::glass::Mode::Light, crate::glass::Mode::Dark] {
            let settings = crate::glass::Settings { mode, ..crate::glass::Settings::default() };
            let t = theme_with(Interface::Glass, Variant::default(), false, &settings);
            let p = styled(&t);
            v.push((format!("glass {mode:?}"), t, p));
        }
        v
    }

    #[test]
    fn the_task_badge_is_pinned_per_look_and_count() {
        let mut got = Vec::new();
        for (name, _, art) in looks() {
            let mut drawn = Vec::new();
            for text in ["1", "7", "42", "99+"] {
                let one = art.paint(text, 1);
                let two = art.paint(text, 2);
                assert_eq!(
                    two.device_size(),
                    (one.width * 2, one.height * 2),
                    "{name} {text}: the box doubles exactly at 2"
                );
                for (d, c) in [(1, &one), (2, &two)] {
                    drawn.push(fnv(c));
                    got.push((format!("{name} {text} @{d}"), fnv(c)));
                }
            }
            let distinct: std::collections::HashSet<_> = drawn.iter().collect();
            assert_eq!(distinct.len(), drawn.len(), "{name}: every count draws apart");
        }
        crate::pins::check("task_badge", &got);
    }
}
