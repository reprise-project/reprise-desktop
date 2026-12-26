//! The Classic colour schemes, as the Appearance tab lists them.

use crate::theme::{Color, ColorScheme};

/// The colours that a Classic scheme shares between surfaces.
const fn shared(c: ColorScheme) -> ColorScheme {
    ColorScheme {
        button_light: c.button_face,
        menu: c.button_face,
        menu_bar: c.button_face,
        window_text: c.button_text,
        menu_text: c.button_text,
        info_text: c.button_text,
        menu_band_top: c.window_frame,
        menu_hilight: c.hilight,
        ..c
    }
}

pub static SCHEMES: &[(&str, ColorScheme)] = &[
    (
        "Ayu Dark",
        shared(ColorScheme {
            active_title: Color::rgb(230, 180, 80),
            gradient_active_title: Color::rgb(255, 180, 84),
            inactive_title: Color::rgb(31, 36, 48),
            gradient_inactive_title: Color::rgb(45, 54, 64),
            title_text: Color::rgb(11, 14, 20),
            inactive_title_text: Color::rgb(138, 145, 153),
            button_face: Color::rgb(17, 21, 28),
            button_hilight: Color::rgb(45, 54, 64),
            button_shadow: Color::rgb(7, 10, 15),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(191, 189, 182),
            background: Color::rgb(7, 10, 15),
            window: Color::rgb(11, 14, 20),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(230, 180, 80),
            hilight_text: Color::rgb(11, 14, 20),
            gray_text: Color::rgb(108, 115, 128),
            menu_band: Color::rgb(230, 180, 80),
            gradient_menu_band: Color::rgb(255, 180, 84),
            menu_band_text: Color::rgb(11, 14, 20),
            desktop_text: Color::rgb(191, 189, 182),
            info_bk: Color::rgb(31, 36, 48),
            hot_light: Color::rgb(255, 180, 84),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Brick",
        shared(ColorScheme {
            active_title: Color::rgb(128, 0, 0),
            gradient_active_title: Color::rgb(176, 115, 63),
            inactive_title: Color::rgb(141, 137, 97),
            gradient_inactive_title: Color::rgb(200, 184, 111),
            title_text: Color::rgb(225, 224, 210),
            inactive_title_text: Color::rgb(225, 224, 210),
            button_face: Color::rgb(194, 191, 165),
            button_hilight: Color::rgb(225, 224, 210),
            button_shadow: Color::rgb(141, 137, 97),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(66, 0, 0),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(128, 0, 0),
            hilight_text: Color::rgb(225, 224, 210),
            gray_text: Color::rgb(141, 137, 97),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Catppuccin Mocha",
        shared(ColorScheme {
            active_title: Color::rgb(203, 166, 247),
            gradient_active_title: Color::rgb(245, 194, 231),
            inactive_title: Color::rgb(69, 71, 90),
            gradient_inactive_title: Color::rgb(88, 91, 112),
            title_text: Color::rgb(30, 30, 46),
            inactive_title_text: Color::rgb(166, 173, 200),
            button_face: Color::rgb(49, 50, 68),
            button_hilight: Color::rgb(88, 91, 112),
            button_shadow: Color::rgb(24, 24, 37),
            button_dk_shadow: Color::rgb(17, 17, 27),
            button_text: Color::rgb(205, 214, 244),
            background: Color::rgb(24, 24, 37),
            window: Color::rgb(30, 30, 46),
            window_frame: Color::rgb(17, 17, 27),
            hilight: Color::rgb(203, 166, 247),
            hilight_text: Color::rgb(30, 30, 46),
            gray_text: Color::rgb(127, 132, 156),
            menu_band: Color::rgb(203, 166, 247),
            gradient_menu_band: Color::rgb(245, 194, 231),
            menu_band_text: Color::rgb(30, 30, 46),
            desktop_text: Color::rgb(205, 214, 244),
            info_bk: Color::rgb(69, 71, 90),
            hot_light: Color::rgb(245, 194, 231),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Desert",
        shared(ColorScheme {
            active_title: Color::rgb(0, 128, 128),
            gradient_active_title: Color::rgb(132, 189, 169),
            inactive_title: Color::rgb(162, 141, 104),
            gradient_inactive_title: Color::rgb(232, 208, 127),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(255, 255, 255),
            button_face: Color::rgb(213, 204, 187),
            button_hilight: Color::rgb(234, 230, 221),
            button_shadow: Color::rgb(162, 141, 104),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(162, 141, 104),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(0, 128, 128),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(162, 141, 104),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(0, 0, 0),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Dracula",
        shared(ColorScheme {
            active_title: Color::rgb(189, 147, 249),
            gradient_active_title: Color::rgb(255, 121, 198),
            inactive_title: Color::rgb(68, 71, 90),
            gradient_inactive_title: Color::rgb(98, 114, 164),
            title_text: Color::rgb(40, 42, 54),
            inactive_title_text: Color::rgb(248, 248, 242),
            button_face: Color::rgb(52, 55, 70),
            button_hilight: Color::rgb(98, 114, 164),
            button_shadow: Color::rgb(33, 34, 44),
            button_dk_shadow: Color::rgb(25, 26, 33),
            button_text: Color::rgb(248, 248, 242),
            background: Color::rgb(33, 34, 44),
            window: Color::rgb(40, 42, 54),
            window_frame: Color::rgb(25, 26, 33),
            hilight: Color::rgb(189, 147, 249),
            hilight_text: Color::rgb(40, 42, 54),
            gray_text: Color::rgb(120, 134, 178),
            menu_band: Color::rgb(189, 147, 249),
            gradient_menu_band: Color::rgb(255, 121, 198),
            menu_band_text: Color::rgb(40, 42, 54),
            desktop_text: Color::rgb(248, 248, 242),
            info_bk: Color::rgb(68, 71, 90),
            hot_light: Color::rgb(255, 121, 198),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Eggplant",
        shared(ColorScheme {
            active_title: Color::rgb(84, 122, 114),
            gradient_active_title: Color::rgb(131, 75, 131),
            inactive_title: Color::rgb(144, 176, 168),
            gradient_inactive_title: Color::rgb(203, 189, 210),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(88, 128, 120),
            button_face: Color::rgb(144, 176, 168),
            button_hilight: Color::rgb(200, 216, 216),
            button_shadow: Color::rgb(88, 128, 120),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(64, 0, 64),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(84, 122, 114),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(88, 128, 120),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "GitHub Dark",
        shared(ColorScheme {
            active_title: Color::rgb(31, 111, 235),
            gradient_active_title: Color::rgb(88, 166, 255),
            inactive_title: Color::rgb(48, 54, 61),
            gradient_inactive_title: Color::rgb(72, 79, 88),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(139, 148, 158),
            button_face: Color::rgb(33, 38, 45),
            button_hilight: Color::rgb(72, 79, 88),
            button_shadow: Color::rgb(22, 27, 34),
            button_dk_shadow: Color::rgb(1, 4, 9),
            button_text: Color::rgb(230, 237, 243),
            background: Color::rgb(22, 27, 34),
            window: Color::rgb(13, 17, 23),
            window_frame: Color::rgb(1, 4, 9),
            hilight: Color::rgb(31, 111, 235),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(139, 148, 158),
            menu_band: Color::rgb(31, 111, 235),
            gradient_menu_band: Color::rgb(88, 166, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(230, 237, 243),
            info_bk: Color::rgb(48, 54, 61),
            hot_light: Color::rgb(88, 166, 255),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Gruvbox Dark",
        shared(ColorScheme {
            active_title: Color::rgb(214, 93, 14),
            gradient_active_title: Color::rgb(254, 128, 25),
            inactive_title: Color::rgb(80, 73, 69),
            gradient_inactive_title: Color::rgb(102, 92, 84),
            title_text: Color::rgb(0, 0, 0),
            inactive_title_text: Color::rgb(168, 153, 132),
            button_face: Color::rgb(60, 56, 54),
            button_hilight: Color::rgb(102, 92, 84),
            button_shadow: Color::rgb(29, 32, 33),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(235, 219, 178),
            background: Color::rgb(29, 32, 33),
            window: Color::rgb(40, 40, 40),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(214, 93, 14),
            hilight_text: Color::rgb(0, 0, 0),
            gray_text: Color::rgb(146, 131, 116),
            menu_band: Color::rgb(214, 93, 14),
            gradient_menu_band: Color::rgb(254, 128, 25),
            menu_band_text: Color::rgb(0, 0, 0),
            desktop_text: Color::rgb(235, 219, 178),
            info_bk: Color::rgb(80, 73, 69),
            hot_light: Color::rgb(254, 128, 25),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "High Contrast #1",
        shared(ColorScheme {
            active_title: Color::rgb(0, 0, 255),
            gradient_active_title: Color::rgb(0, 0, 255),
            inactive_title: Color::rgb(0, 255, 255),
            gradient_inactive_title: Color::rgb(0, 255, 255),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(0, 0, 0),
            button_face: Color::rgb(0, 0, 0),
            button_hilight: Color::rgb(127, 127, 127),
            button_shadow: Color::rgb(0, 0, 0),
            button_dk_shadow: Color::rgb(127, 127, 127),
            button_text: Color::rgb(255, 255, 255),
            background: Color::rgb(0, 0, 0),
            window: Color::rgb(0, 0, 0),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(0, 0, 255),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(128, 128, 128),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(216, 112, 216),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "High Contrast #2",
        shared(ColorScheme {
            active_title: Color::rgb(0, 255, 255),
            gradient_active_title: Color::rgb(0, 255, 255),
            inactive_title: Color::rgb(0, 0, 255),
            gradient_inactive_title: Color::rgb(0, 0, 0),
            title_text: Color::rgb(0, 0, 0),
            inactive_title_text: Color::rgb(255, 255, 255),
            button_face: Color::rgb(0, 0, 0),
            button_hilight: Color::rgb(127, 127, 127),
            button_shadow: Color::rgb(0, 0, 0),
            button_dk_shadow: Color::rgb(127, 127, 127),
            button_text: Color::rgb(0, 255, 0),
            background: Color::rgb(0, 0, 0),
            window: Color::rgb(0, 0, 0),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(0, 255, 255),
            hilight_text: Color::rgb(0, 0, 0),
            gray_text: Color::rgb(128, 128, 128),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(216, 112, 216),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "High Contrast Black",
        shared(ColorScheme {
            active_title: Color::rgb(128, 0, 128),
            gradient_active_title: Color::rgb(128, 0, 128),
            inactive_title: Color::rgb(0, 128, 0),
            gradient_inactive_title: Color::rgb(0, 0, 0),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(255, 255, 255),
            button_face: Color::rgb(0, 0, 0),
            button_hilight: Color::rgb(127, 127, 127),
            button_shadow: Color::rgb(0, 0, 0),
            button_dk_shadow: Color::rgb(127, 127, 127),
            button_text: Color::rgb(255, 255, 255),
            background: Color::rgb(0, 0, 0),
            window: Color::rgb(0, 0, 0),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(128, 0, 128),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(128, 128, 128),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(216, 112, 216),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "High Contrast White",
        shared(ColorScheme {
            active_title: Color::rgb(0, 0, 0),
            gradient_active_title: Color::rgb(0, 0, 0),
            inactive_title: Color::rgb(255, 255, 255),
            gradient_inactive_title: Color::rgb(255, 255, 255),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(0, 0, 0),
            button_face: Color::rgb(255, 255, 255),
            button_hilight: Color::rgb(255, 255, 255),
            button_shadow: Color::rgb(170, 170, 170),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(255, 255, 255),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(0, 0, 0),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(128, 128, 128),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(0, 0, 0),
            info_bk: Color::rgb(255, 255, 255),
            hot_light: Color::rgb(0, 0, 0),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Lilac",
        shared(ColorScheme {
            active_title: Color::rgb(90, 78, 177),
            gradient_active_title: Color::rgb(182, 143, 203),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(184, 180, 208),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(255, 255, 255),
            button_face: Color::rgb(174, 168, 217),
            button_hilight: Color::rgb(216, 213, 236),
            button_shadow: Color::rgb(90, 78, 177),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(0, 0, 0),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(90, 78, 177),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(90, 78, 177),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Maple",
        shared(ColorScheme {
            active_title: Color::rgb(128, 0, 0),
            gradient_active_title: Color::rgb(191, 156, 55),
            inactive_title: Color::rgb(198, 166, 70),
            gradient_inactive_title: Color::rgb(223, 199, 136),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(242, 236, 215),
            button_face: Color::rgb(230, 216, 174),
            button_hilight: Color::rgb(242, 236, 215),
            button_shadow: Color::rgb(198, 166, 70),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(0, 0, 0),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(128, 0, 0),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(198, 166, 70),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Marine",
        shared(ColorScheme {
            active_title: Color::rgb(0, 0, 128),
            gradient_active_title: Color::rgb(23, 179, 191),
            inactive_title: Color::rgb(72, 144, 136),
            gradient_inactive_title: Color::rgb(120, 204, 216),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(192, 192, 192),
            button_face: Color::rgb(136, 192, 184),
            button_hilight: Color::rgb(200, 224, 216),
            button_shadow: Color::rgb(72, 144, 136),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(44, 78, 71),
            window: Color::rgb(200, 224, 216),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(0, 0, 128),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(72, 144, 136),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Monokai",
        shared(ColorScheme {
            active_title: Color::rgb(249, 38, 114),
            gradient_active_title: Color::rgb(253, 151, 31),
            inactive_title: Color::rgb(62, 61, 50),
            gradient_inactive_title: Color::rgb(73, 72, 62),
            title_text: Color::rgb(0, 0, 0),
            inactive_title_text: Color::rgb(144, 144, 138),
            button_face: Color::rgb(39, 40, 34),
            button_hilight: Color::rgb(73, 72, 62),
            button_shadow: Color::rgb(20, 21, 17),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(248, 248, 242),
            background: Color::rgb(20, 21, 17),
            window: Color::rgb(30, 31, 28),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(249, 38, 114),
            hilight_text: Color::rgb(0, 0, 0),
            gray_text: Color::rgb(117, 113, 94),
            menu_band: Color::rgb(249, 38, 114),
            gradient_menu_band: Color::rgb(253, 151, 31),
            menu_band_text: Color::rgb(0, 0, 0),
            desktop_text: Color::rgb(248, 248, 242),
            info_bk: Color::rgb(62, 61, 50),
            hot_light: Color::rgb(253, 151, 31),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Night Owl",
        shared(ColorScheme {
            active_title: Color::rgb(126, 87, 194),
            gradient_active_title: Color::rgb(199, 146, 234),
            inactive_title: Color::rgb(18, 45, 66),
            gradient_inactive_title: Color::rgb(29, 59, 83),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(95, 126, 151),
            button_face: Color::rgb(11, 41, 66),
            button_hilight: Color::rgb(29, 59, 83),
            button_shadow: Color::rgb(1, 14, 26),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(214, 222, 235),
            background: Color::rgb(1, 14, 26),
            window: Color::rgb(1, 22, 39),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(126, 87, 194),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(99, 119, 119),
            menu_band: Color::rgb(126, 87, 194),
            gradient_menu_band: Color::rgb(199, 146, 234),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(214, 222, 235),
            info_bk: Color::rgb(11, 37, 58),
            hot_light: Color::rgb(199, 146, 234),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Nord",
        shared(ColorScheme {
            active_title: Color::rgb(94, 129, 172),
            gradient_active_title: Color::rgb(136, 192, 208),
            inactive_title: Color::rgb(67, 76, 94),
            gradient_inactive_title: Color::rgb(76, 86, 106),
            title_text: Color::rgb(0, 0, 0),
            inactive_title_text: Color::rgb(216, 222, 233),
            button_face: Color::rgb(59, 66, 82),
            button_hilight: Color::rgb(76, 86, 106),
            button_shadow: Color::rgb(36, 41, 51),
            button_dk_shadow: Color::rgb(25, 28, 34),
            button_text: Color::rgb(236, 239, 244),
            background: Color::rgb(36, 41, 51),
            window: Color::rgb(46, 52, 64),
            window_frame: Color::rgb(25, 28, 34),
            hilight: Color::rgb(94, 129, 172),
            hilight_text: Color::rgb(0, 0, 0),
            gray_text: Color::rgb(135, 145, 166),
            menu_band: Color::rgb(94, 129, 172),
            gradient_menu_band: Color::rgb(136, 192, 208),
            menu_band_text: Color::rgb(0, 0, 0),
            desktop_text: Color::rgb(236, 239, 244),
            info_bk: Color::rgb(67, 76, 94),
            hot_light: Color::rgb(136, 192, 208),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "One Dark",
        shared(ColorScheme {
            active_title: Color::rgb(82, 139, 255),
            gradient_active_title: Color::rgb(97, 175, 239),
            inactive_title: Color::rgb(62, 68, 81),
            gradient_inactive_title: Color::rgb(75, 82, 99),
            title_text: Color::rgb(0, 0, 0),
            inactive_title_text: Color::rgb(157, 165, 180),
            button_face: Color::rgb(40, 44, 52),
            button_hilight: Color::rgb(62, 68, 81),
            button_shadow: Color::rgb(24, 26, 31),
            button_dk_shadow: Color::rgb(16, 18, 21),
            button_text: Color::rgb(171, 178, 191),
            background: Color::rgb(24, 26, 31),
            window: Color::rgb(33, 37, 43),
            window_frame: Color::rgb(16, 18, 21),
            hilight: Color::rgb(82, 139, 255),
            hilight_text: Color::rgb(0, 0, 0),
            gray_text: Color::rgb(114, 121, 134),
            menu_band: Color::rgb(82, 139, 255),
            gradient_menu_band: Color::rgb(97, 175, 239),
            menu_band_text: Color::rgb(0, 0, 0),
            desktop_text: Color::rgb(171, 178, 191),
            info_bk: Color::rgb(44, 49, 58),
            hot_light: Color::rgb(97, 175, 239),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Plum",
        shared(ColorScheme {
            active_title: Color::rgb(72, 64, 96),
            gradient_active_title: Color::rgb(159, 131, 183),
            inactive_title: Color::rgb(120, 96, 88),
            gradient_inactive_title: Color::rgb(168, 152, 119),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(168, 152, 144),
            button_face: Color::rgb(168, 152, 144),
            button_hilight: Color::rgb(216, 208, 200),
            button_shadow: Color::rgb(120, 96, 88),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(64, 40, 64),
            window: Color::rgb(216, 208, 200),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(72, 64, 96),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(120, 96, 88),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Pumpkin",
        shared(ColorScheme {
            active_title: Color::rgb(215, 165, 47),
            gradient_active_title: Color::rgb(224, 204, 136),
            inactive_title: Color::rgb(160, 160, 164),
            gradient_inactive_title: Color::rgb(208, 204, 144),
            title_text: Color::rgb(0, 0, 0),
            inactive_title_text: Color::rgb(245, 234, 207),
            button_face: Color::rgb(236, 213, 157),
            button_hilight: Color::rgb(245, 234, 207),
            button_shadow: Color::rgb(215, 165, 47),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(66, 0, 66),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(128, 0, 128),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(215, 165, 47),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Rainy Day",
        shared(ColorScheme {
            active_title: Color::rgb(79, 101, 125),
            gradient_active_title: Color::rgb(128, 180, 208),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(176, 188, 208),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(193, 204, 217),
            button_face: Color::rgb(131, 153, 177),
            button_hilight: Color::rgb(193, 204, 217),
            button_shadow: Color::rgb(79, 101, 125),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(0, 0, 0),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(79, 101, 125),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(79, 101, 125),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Red, White, and Blue",
        shared(ColorScheme {
            active_title: Color::rgb(128, 0, 0),
            gradient_active_title: Color::rgb(0, 16, 168),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(186, 190, 201),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(192, 192, 192),
            button_face: Color::rgb(192, 192, 192),
            button_hilight: Color::rgb(255, 255, 255),
            button_shadow: Color::rgb(128, 128, 128),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(0, 0, 66),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(128, 0, 0),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(128, 128, 128),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Rose",
        shared(ColorScheme {
            active_title: Color::rgb(159, 96, 112),
            gradient_active_title: Color::rgb(216, 204, 208),
            inactive_title: Color::rgb(160, 160, 164),
            gradient_inactive_title: Color::rgb(208, 212, 208),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(125, 125, 125),
            button_face: Color::rgb(207, 175, 183),
            button_hilight: Color::rgb(231, 216, 220),
            button_shadow: Color::rgb(159, 96, 112),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(128, 128, 128),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(159, 96, 112),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(159, 96, 112),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Slate",
        shared(ColorScheme {
            active_title: Color::rgb(80, 120, 142),
            gradient_active_title: Color::rgb(136, 183, 215),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(159, 188, 200),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(192, 192, 192),
            button_face: Color::rgb(157, 185, 200),
            button_hilight: Color::rgb(206, 220, 227),
            button_shadow: Color::rgb(85, 128, 151),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(65, 65, 65),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(80, 120, 142),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(85, 128, 151),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Spruce",
        shared(ColorScheme {
            active_title: Color::rgb(74, 126, 84),
            gradient_active_title: Color::rgb(151, 200, 232),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(167, 204, 176),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(208, 227, 211),
            button_face: Color::rgb(162, 200, 169),
            button_hilight: Color::rgb(208, 227, 211),
            button_shadow: Color::rgb(89, 151, 100),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(33, 63, 33),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(74, 126, 84),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(89, 151, 100),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Storm",
        shared(ColorScheme {
            active_title: Color::rgb(127, 0, 128),
            gradient_active_title: Color::rgb(55, 139, 176),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(167, 172, 167),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(192, 192, 192),
            button_face: Color::rgb(192, 192, 192),
            button_hilight: Color::rgb(255, 255, 255),
            button_shadow: Color::rgb(128, 128, 128),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(0, 0, 0),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(127, 0, 128),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(128, 128, 128),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Teal",
        shared(ColorScheme {
            active_title: Color::rgb(0, 128, 128),
            gradient_active_title: Color::rgb(0, 203, 215),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(151, 200, 184),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(255, 251, 240),
            button_face: Color::rgb(192, 192, 192),
            button_hilight: Color::rgb(255, 255, 255),
            button_shadow: Color::rgb(128, 128, 128),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(0, 64, 64),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(0, 128, 128),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(128, 128, 128),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Tokyo Night",
        shared(ColorScheme {
            active_title: Color::rgb(61, 89, 161),
            gradient_active_title: Color::rgb(122, 162, 247),
            inactive_title: Color::rgb(65, 72, 104),
            gradient_inactive_title: Color::rgb(86, 95, 137),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(169, 177, 214),
            button_face: Color::rgb(36, 40, 59),
            button_hilight: Color::rgb(65, 72, 104),
            button_shadow: Color::rgb(22, 22, 30),
            button_dk_shadow: Color::rgb(15, 15, 20),
            button_text: Color::rgb(192, 202, 245),
            background: Color::rgb(22, 22, 30),
            window: Color::rgb(26, 27, 38),
            window_frame: Color::rgb(15, 15, 20),
            hilight: Color::rgb(61, 89, 161),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(115, 122, 162),
            menu_band: Color::rgb(61, 89, 161),
            gradient_menu_band: Color::rgb(122, 162, 247),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(192, 202, 245),
            info_bk: Color::rgb(41, 46, 66),
            hot_light: Color::rgb(122, 162, 247),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Wheat",
        shared(ColorScheme {
            active_title: Color::rgb(120, 120, 0),
            gradient_active_title: Color::rgb(200, 176, 72),
            inactive_title: Color::rgb(188, 188, 65),
            gradient_inactive_title: Color::rgb(184, 184, 128),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(255, 255, 255),
            button_face: Color::rgb(222, 222, 160),
            button_hilight: Color::rgb(238, 238, 208),
            button_shadow: Color::rgb(188, 188, 65),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(0, 64, 29),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(120, 120, 0),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(188, 188, 65),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    (
        "Reprise Classic",
        shared(ColorScheme {
            active_title: Color::rgb(0, 0, 128),
            gradient_active_title: Color::rgb(15, 132, 208),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(181, 181, 181),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(192, 192, 192),
            button_face: Color::rgb(192, 192, 192),
            button_hilight: Color::rgb(255, 255, 255),
            button_shadow: Color::rgb(128, 128, 128),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(58, 110, 165),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            hilight: Color::rgb(0, 0, 128),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(128, 128, 128),
            menu_band: Color::rgb(0, 0, 128),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            hot_light: Color::rgb(0, 0, 128),
            ..ColorScheme::DEFAULT
        }),
    ),
    ("Reprise Standard", ColorScheme::DEFAULT),
];

pub fn names() -> impl Iterator<Item = &'static str> {
    SCHEMES.iter().map(|(n, _)| *n)
}

pub fn scheme(name: &str) -> Option<ColorScheme> {
    SCHEMES.iter().find(|(n, _)| *n == name).map(|(_, c)| c.clone())
}

pub fn name_of(cs: &ColorScheme) -> Option<&'static str> {
    SCHEMES.iter().find(|(_, c)| c == cs).map(|(n, _)| *n)
}

/// In these, art drops its own colours for the scheme's. A `[colors]` override ends it.
pub fn is_high_contrast(cs: &ColorScheme) -> bool {
    SCHEMES.iter().any(|(n, c)| n.starts_with("High Contrast") && c == cs)
}

/// For a 1 px line alone on `cs`'s face or window: the shadow, which High Contrast has at or near
/// its face, so there the text colour.
pub fn line(cs: &ColorScheme) -> Color {
    match is_high_contrast(cs) {
        true => cs.button_text,
        false => cs.button_shadow,
    }
}

/// For a title or line on the dark dim over the screen. High Contrast's highlight text may be black
/// there.
pub fn on_dim(cs: &ColorScheme) -> Color {
    match is_high_contrast(cs) && cs.button_text.luminance() > cs.hilight_text.luminance() {
        true => cs.button_text,
        false => cs.hilight_text,
    }
}

/// Black and White, as Classic and as Glass wear them.
#[cfg(test)]
pub(crate) fn high_contrast_themes() -> Vec<(String, crate::theme::Theme)> {
    use crate::glass::{Settings, contrast::Contrast};

    use crate::theme::Theme;
    [Contrast::Black, Contrast::White]
        .into_iter()
        .flat_map(|k| {
            let classic = Theme { colors: k.colors(), ..Theme::default() };
            let glass = Settings { contrast: Some(k), ..Settings::default() };
            let glass = crate::interfaces::glass(&glass);
            [(format!("Classic {k:?}"), classic), (format!("Glass {k:?}"), glass)]
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn high_contrast_glass() -> Vec<(String, crate::theme::Theme)> {
    use crate::glass::{Settings, Style, contrast::Contrast};

    [Style::Glass, Style::Onyx]
        .into_iter()
        .flat_map(|style| Contrast::ALL.map(|k| (style, k)))
        .map(|(style, k)| {
            let g = Settings { style, contrast: Some(k), ..Settings::default() };
            let theme = crate::interfaces::glass(&g);
            (format!("{style:?} {k:?}"), theme)
        })
        .collect()
}

/// Whether `argb` is one of `cs`'s colours, or two blended as on an anti-aliased edge.
#[cfg(test)]
pub(crate) fn in_scheme(cs: &ColorScheme, argb: u32) -> bool {
    let inks: Vec<Color> = cs.pairs().into_iter().map(|(_, c)| c).collect();
    let ch = |v: u32, k: u32| f64::from((v >> k) & 0xFF);
    let p = [16, 8, 0].map(|k| ch(argb, k));
    inks.iter().flat_map(|a| inks.iter().map(move |b| (a, b))).any(|(a, b)| {
        let (a, b) = ([a.r, a.g, a.b].map(f64::from), [b.r, b.g, b.b].map(f64::from));
        let d: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
        let len = d.iter().map(|v| v * v).sum::<f64>();
        let t = if len == 0.0 {
            0.0
        } else {
            ((0..3).map(|i| (p[i] - a[i]) * d[i]).sum::<f64>() / len).clamp(0.0, 1.0)
        };
        (0..3).map(|i| (p[i] - a[i] - t * d[i]).powi(2)).sum::<f64>() <= 4.0
    })
}

pub const PALETTE: [Color; 20] = [
    Color::rgb(255, 255, 255),
    Color::rgb(0, 0, 0),
    Color::rgb(192, 192, 192),
    Color::rgb(128, 128, 128),
    Color::rgb(255, 0, 0),
    Color::rgb(128, 0, 0),
    Color::rgb(255, 255, 0),
    Color::rgb(128, 128, 0),
    Color::rgb(0, 255, 0),
    Color::rgb(0, 128, 0),
    Color::rgb(0, 255, 255),
    Color::rgb(0, 128, 128),
    Color::rgb(0, 0, 255),
    Color::rgb(0, 0, 128),
    Color::rgb(255, 0, 255),
    Color::rgb(128, 0, 128),
    Color::rgb(192, 220, 192),
    Color::rgb(166, 202, 240),
    Color::rgb(255, 251, 240),
    Color::rgb(160, 160, 164),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reprise_standard_is_the_default_scheme() {
        assert_eq!(scheme("Reprise Standard"), Some(ColorScheme::default()));
        assert_eq!(name_of(&ColorScheme::default()), Some("Reprise Standard"));
        assert!(scheme("Nonexistent").is_none());
    }

    /// The text-on-fill pairs with their WCAG ratios.
    fn text_pairs(cs: &ColorScheme) -> [(&'static str, f64); 7] {
        [
            ("hilight_text", cs.hilight_text.contrast(cs.hilight)),
            ("menu_text", cs.menu_text.contrast(cs.menu)),
            ("window_text", cs.window_text.contrast(cs.window)),
            ("button_text", cs.button_text.contrast(cs.button_face)),
            ("title_text", cs.title_text.contrast(cs.active_title)),
            ("info_text", cs.info_text.contrast(cs.info_bk)),
            ("hot_light", cs.hot_light.contrast(cs.button_face)),
        ]
    }

    #[test]
    fn every_schemes_text_is_4_5_to_1_on_its_fill_and_high_contrast_7_to_1() {
        for (name, cs) in SCHEMES {
            let least = if name.starts_with("High Contrast") { 7.0 } else { 4.5 };
            for (what, ratio) in text_pairs(cs) {
                assert!(ratio >= least, "{name}: {what} is {least}:1 on its fill, got {ratio:.2}");
            }
            if !name.starts_with("High Contrast") {
                continue;
            }
            for (what, ink, bar) in [
                ("title", cs.title_text, cs.gradient_active_title),
                ("inactive title", cs.inactive_title_text, cs.inactive_title),
                ("inactive title", cs.inactive_title_text, cs.gradient_inactive_title),
            ] {
                let ratio = ink.contrast(bar);
                assert!(ratio >= 4.5, "{name}: {what} is 4.5:1 on {bar:?}, got {ratio:.2}");
            }
        }
    }

    #[test]
    fn dark_faced_schemes_grey_text_is_3_to_1_on_the_face_and_2_to_1_under_button_text() {
        for (name, cs) in SCHEMES {
            if cs.button_face.luminance() > crate::classic::widgets::DARK_FACE {
                continue;
            }
            let on_face = cs.gray_text.contrast(cs.button_face);
            assert!(on_face >= 3.0, "{name}: gray_text is 3:1 on the face, got {on_face:.2}");
            let step = cs.button_text.contrast(cs.gray_text);
            assert!(step >= 2.0, "{name}: button_text is 2:1 against gray_text, got {step:.2}");
        }
    }

    /// The least ratio of `ink` on the rows of a bar or pane that its letters stand on.
    fn on_rows(ink: Color, down: crate::blue::scheme::Grad) -> f64 {
        let row = |t| crate::blue::scheme::at(down, f64::from(t) / 100.0);
        let ground = |t| crate::theme::packed(crate::shape::pack(row(t)));
        (30..=72).map(|t| ink.contrast(ground(t))).fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn every_blue_scheme_and_twins_text_is_4_5_to_1_on_its_fill() {
        let mut pale = Vec::new();
        for v in crate::blue::Tone::ALL {
            let s = v.scheme();
            let (cs, i) = (&s.system, &s.inks);
            let group = i.group_label;
            let detail = crate::blue::startpanel::detail_ink(cs);
            let held = crate::blue::style_for(v)
                .text_color(crate::style::Part::ToolbarButton, crate::style::State::Pressed)
                .unwrap_or(cs.button_text);
            let pairs = text_pairs(cs).into_iter().chain([
                ("group label", group.contrast(cs.button_face)),
                ("group label on a tab page", on_rows(group, s.tab_pane.down)),
                ("address label", on_rows(i.rebar_label, s.rebar.down)),
                ("held toolbar label", on_rows(held, s.toolbar_button.pressed.down)),
                ("task pane link", i.task_link.contrast(s.task_group_body.across[1].1)),
                ("place", s.start_menu.places_ink.contrast(s.start_menu.places)),
                ("program's second line", detail.contrast(cs.window)),
            ]);
            let mut least = |what: &str, ratio: f64, least| {
                if ratio < least {
                    pale.push(format!("{v:?}: {what} is {least}:1 on its fill, got {ratio:.2}"));
                }
            };
            for (what, ratio) in pairs {
                least(what, ratio, 4.5);
            }
            use crate::blue::Variant::{Blue, Cobalt, Sapphire};
            // Their light bars carry a pale title.
            if !v.dark && matches!(v.variant, Blue | Cobalt | Sapphire) {
                continue;
            }
            for f in [&s.caption, &s.max_caption] {
                least("inactive title", on_rows(i.title_inactive, f.inactive.down), 3.0);
            }
        }
        assert!(pale.is_empty(), "{pale:#?}");
    }

    #[test]
    fn glass_text_and_links_are_4_5_to_1_on_their_fill_light_and_dark() {
        use crate::glass;
        for mode in [glass::Mode::Light, glass::Mode::Dark] {
            let cs = crate::interfaces::glass_theme(mode).colors;
            for (what, ratio) in text_pairs(&cs) {
                assert!(
                    ratio >= 4.5,
                    "Glass {mode:?}: {what} is 4.5:1 on its fill, got {ratio:.2}"
                );
            }
        }
    }

    #[test]
    fn schemes_are_alphabetical_with_the_reprise_schemes_last() {
        let names: Vec<_> = names().collect();
        let (rest, reprise) = names.split_at(names.len() - 2);
        assert_eq!(reprise, ["Reprise Classic", "Reprise Standard"]);
        assert!(rest.windows(2).all(|w| w[0] < w[1]));
    }
}
