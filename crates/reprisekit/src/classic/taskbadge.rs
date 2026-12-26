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
    use crate::pins::fnv;

    #[test]
    fn the_task_badge_is_pinned_per_look_and_count() {
        let mut got = Vec::new();
        for (name, theme) in crate::interfaces::four_looks() {
            let art = theme.look.style().and_then(|s| s.task_badge).unwrap_or(&super::ART);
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
