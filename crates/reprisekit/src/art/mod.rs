//! Drawn icons and glyphs that look the same in every interface.

pub mod brokenmark;
pub mod clockface;
pub mod cmdglyph;
pub mod devicon;
pub mod folderpic;
pub mod glyph;
pub mod goarrow;
pub mod icons;
pub mod infosign;
pub mod lockkey;
pub mod logo;
pub mod noteicon;
pub mod printbadge;
pub mod programicon;
pub mod shield;
pub mod signalbars;
pub mod standin;
pub mod userpic;
pub mod viewsicon;

#[cfg(test)]
mod tests {
    use crate::look::styled::fixture::{clear_corner, soft_edge};

    #[test]
    fn each_mark_has_a_clear_corner_and_soft_edges_at_scale_2() {
        use super::cmdglyph::CmdGlyph;
        let accent = crate::theme::Color::rgb(0x31, 0x6A, 0xC5);
        let marks = [
            ("cut", super::cmdglyph::canvas(CmdGlyph::Cut, 16, 2)),
            ("zoom in", super::cmdglyph::canvas(CmdGlyph::ZoomIn, 16, 2)),
            ("back", super::goarrow::draw(super::goarrow::Arrow::Back, 32)),
            ("up", super::goarrow::draw(super::goarrow::Arrow::Up, 48)),
            ("info", super::infosign::draw(64)),
            ("folder", super::folderpic::draw(32, 2, (40, 30), (40, 30), |_, _| 0xFF00_00FF)),
            ("lock key", super::lockkey::draw(super::lockkey::LockKey::Num, false, 2)),
            ("note", super::noteicon::draw(48)),
            ("program", super::programicon::draw(32)),
            ("shield", super::shield::draw(true, 2)),
            ("pie", crate::pieart::paint(0.3, &crate::classic::pie::PALETTE, 2)),
            ("rings", crate::locate::rings(0.4, accent, 2)),
        ];
        for (name, c) in marks {
            assert!(clear_corner(&c) && soft_edge(&c), "{name}");
        }
    }
}
