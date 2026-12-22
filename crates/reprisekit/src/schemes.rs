//! The Classic colour schemes, as the Appearance tab lists them. Ten dark
//! schemes come from editor palettes via `scripts/dark-schemes.py`, which
//! regenerates their entries.

use crate::theme::{Color, ColorScheme};

pub static SCHEMES: &[(&str, ColorScheme)] = &[
    (
        "Ayu Dark",
        ColorScheme {
            active_title: Color::rgb(230, 180, 80),
            gradient_active_title: Color::rgb(255, 180, 84),
            inactive_title: Color::rgb(31, 36, 48),
            gradient_inactive_title: Color::rgb(45, 54, 64),
            title_text: Color::rgb(11, 14, 20),
            inactive_title_text: Color::rgb(138, 145, 153),
            button_face: Color::rgb(17, 21, 28),
            button_hilight: Color::rgb(45, 54, 64),
            button_light: Color::rgb(17, 21, 28),
            button_shadow: Color::rgb(7, 10, 15),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(191, 189, 182),
            background: Color::rgb(7, 10, 15),
            window: Color::rgb(11, 14, 20),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(191, 189, 182),
            hilight: Color::rgb(230, 180, 80),
            hilight_text: Color::rgb(11, 14, 20),
            gray_text: Color::rgb(108, 115, 128),
            menu: Color::rgb(17, 21, 28),
            menu_text: Color::rgb(191, 189, 182),
            menu_band: Color::rgb(230, 180, 80),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(255, 180, 84),
            menu_band_text: Color::rgb(11, 14, 20),
            desktop_text: Color::rgb(191, 189, 182),
            info_bk: Color::rgb(31, 36, 48),
            info_text: Color::rgb(191, 189, 182),
            hot_light: Color::rgb(255, 180, 84),
            menu_hilight: Color::rgb(230, 180, 80),
            menu_bar: Color::rgb(17, 21, 28),
        },
    ),
    (
        "Brick",
        ColorScheme {
            active_title: Color::rgb(128, 0, 0),
            gradient_active_title: Color::rgb(176, 115, 63),
            inactive_title: Color::rgb(141, 137, 97),
            gradient_inactive_title: Color::rgb(200, 184, 111),
            title_text: Color::rgb(225, 224, 210),
            inactive_title_text: Color::rgb(225, 224, 210),
            button_face: Color::rgb(194, 191, 165),
            button_hilight: Color::rgb(225, 224, 210),
            button_light: Color::rgb(194, 191, 165),
            button_shadow: Color::rgb(141, 137, 97),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(66, 0, 0),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(128, 0, 0),
            hilight_text: Color::rgb(225, 224, 210),
            gray_text: Color::rgb(141, 137, 97),
            menu: Color::rgb(194, 191, 165),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(128, 0, 0),
            menu_bar: Color::rgb(194, 191, 165),
        },
    ),
    (
        "Catppuccin Mocha",
        ColorScheme {
            active_title: Color::rgb(203, 166, 247),
            gradient_active_title: Color::rgb(245, 194, 231),
            inactive_title: Color::rgb(69, 71, 90),
            gradient_inactive_title: Color::rgb(88, 91, 112),
            title_text: Color::rgb(30, 30, 46),
            inactive_title_text: Color::rgb(166, 173, 200),
            button_face: Color::rgb(49, 50, 68),
            button_hilight: Color::rgb(88, 91, 112),
            button_light: Color::rgb(49, 50, 68),
            button_shadow: Color::rgb(24, 24, 37),
            button_dk_shadow: Color::rgb(17, 17, 27),
            button_text: Color::rgb(205, 214, 244),
            background: Color::rgb(24, 24, 37),
            window: Color::rgb(30, 30, 46),
            window_frame: Color::rgb(17, 17, 27),
            window_text: Color::rgb(205, 214, 244),
            hilight: Color::rgb(203, 166, 247),
            hilight_text: Color::rgb(30, 30, 46),
            gray_text: Color::rgb(127, 132, 156),
            menu: Color::rgb(49, 50, 68),
            menu_text: Color::rgb(205, 214, 244),
            menu_band: Color::rgb(203, 166, 247),
            menu_band_top: Color::rgb(17, 17, 27),
            gradient_menu_band: Color::rgb(245, 194, 231),
            menu_band_text: Color::rgb(30, 30, 46),
            desktop_text: Color::rgb(205, 214, 244),
            info_bk: Color::rgb(69, 71, 90),
            info_text: Color::rgb(205, 214, 244),
            hot_light: Color::rgb(245, 194, 231),
            menu_hilight: Color::rgb(203, 166, 247),
            menu_bar: Color::rgb(49, 50, 68),
        },
    ),
    (
        "Desert",
        ColorScheme {
            active_title: Color::rgb(0, 128, 128),
            gradient_active_title: Color::rgb(132, 189, 169),
            inactive_title: Color::rgb(162, 141, 104),
            gradient_inactive_title: Color::rgb(232, 208, 127),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(255, 255, 255),
            button_face: Color::rgb(213, 204, 187),
            button_hilight: Color::rgb(234, 230, 221),
            button_light: Color::rgb(213, 204, 187),
            button_shadow: Color::rgb(162, 141, 104),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(162, 141, 104),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(0, 128, 128),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(162, 141, 104),
            menu: Color::rgb(213, 204, 187),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(0, 0, 0),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(0, 128, 128),
            menu_bar: Color::rgb(213, 204, 187),
        },
    ),
    (
        "Dracula",
        ColorScheme {
            active_title: Color::rgb(189, 147, 249),
            gradient_active_title: Color::rgb(255, 121, 198),
            inactive_title: Color::rgb(68, 71, 90),
            gradient_inactive_title: Color::rgb(98, 114, 164),
            title_text: Color::rgb(40, 42, 54),
            inactive_title_text: Color::rgb(248, 248, 242),
            button_face: Color::rgb(52, 55, 70),
            button_hilight: Color::rgb(98, 114, 164),
            button_light: Color::rgb(52, 55, 70),
            button_shadow: Color::rgb(33, 34, 44),
            button_dk_shadow: Color::rgb(25, 26, 33),
            button_text: Color::rgb(248, 248, 242),
            background: Color::rgb(33, 34, 44),
            window: Color::rgb(40, 42, 54),
            window_frame: Color::rgb(25, 26, 33),
            window_text: Color::rgb(248, 248, 242),
            hilight: Color::rgb(189, 147, 249),
            hilight_text: Color::rgb(40, 42, 54),
            gray_text: Color::rgb(120, 134, 178),
            menu: Color::rgb(52, 55, 70),
            menu_text: Color::rgb(248, 248, 242),
            menu_band: Color::rgb(189, 147, 249),
            menu_band_top: Color::rgb(25, 26, 33),
            gradient_menu_band: Color::rgb(255, 121, 198),
            menu_band_text: Color::rgb(40, 42, 54),
            desktop_text: Color::rgb(248, 248, 242),
            info_bk: Color::rgb(68, 71, 90),
            info_text: Color::rgb(248, 248, 242),
            hot_light: Color::rgb(255, 121, 198),
            menu_hilight: Color::rgb(189, 147, 249),
            menu_bar: Color::rgb(52, 55, 70),
        },
    ),
    (
        "Eggplant",
        ColorScheme {
            active_title: Color::rgb(84, 122, 114),
            gradient_active_title: Color::rgb(131, 75, 131),
            inactive_title: Color::rgb(144, 176, 168),
            gradient_inactive_title: Color::rgb(203, 189, 210),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(88, 128, 120),
            button_face: Color::rgb(144, 176, 168),
            button_hilight: Color::rgb(200, 216, 216),
            button_light: Color::rgb(144, 176, 168),
            button_shadow: Color::rgb(88, 128, 120),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(64, 0, 64),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(84, 122, 114),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(88, 128, 120),
            menu: Color::rgb(144, 176, 168),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(84, 122, 114),
            menu_bar: Color::rgb(144, 176, 168),
        },
    ),
    (
        "GitHub Dark",
        ColorScheme {
            active_title: Color::rgb(31, 111, 235),
            gradient_active_title: Color::rgb(88, 166, 255),
            inactive_title: Color::rgb(48, 54, 61),
            gradient_inactive_title: Color::rgb(72, 79, 88),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(139, 148, 158),
            button_face: Color::rgb(33, 38, 45),
            button_hilight: Color::rgb(72, 79, 88),
            button_light: Color::rgb(33, 38, 45),
            button_shadow: Color::rgb(22, 27, 34),
            button_dk_shadow: Color::rgb(1, 4, 9),
            button_text: Color::rgb(230, 237, 243),
            background: Color::rgb(22, 27, 34),
            window: Color::rgb(13, 17, 23),
            window_frame: Color::rgb(1, 4, 9),
            window_text: Color::rgb(230, 237, 243),
            hilight: Color::rgb(31, 111, 235),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(139, 148, 158),
            menu: Color::rgb(33, 38, 45),
            menu_text: Color::rgb(230, 237, 243),
            menu_band: Color::rgb(31, 111, 235),
            menu_band_top: Color::rgb(1, 4, 9),
            gradient_menu_band: Color::rgb(88, 166, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(230, 237, 243),
            info_bk: Color::rgb(48, 54, 61),
            info_text: Color::rgb(230, 237, 243),
            hot_light: Color::rgb(88, 166, 255),
            menu_hilight: Color::rgb(31, 111, 235),
            menu_bar: Color::rgb(33, 38, 45),
        },
    ),
    (
        "Gruvbox Dark",
        ColorScheme {
            active_title: Color::rgb(214, 93, 14),
            gradient_active_title: Color::rgb(254, 128, 25),
            inactive_title: Color::rgb(80, 73, 69),
            gradient_inactive_title: Color::rgb(102, 92, 84),
            title_text: Color::rgb(0, 0, 0),
            inactive_title_text: Color::rgb(168, 153, 132),
            button_face: Color::rgb(60, 56, 54),
            button_hilight: Color::rgb(102, 92, 84),
            button_light: Color::rgb(60, 56, 54),
            button_shadow: Color::rgb(29, 32, 33),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(235, 219, 178),
            background: Color::rgb(29, 32, 33),
            window: Color::rgb(40, 40, 40),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(235, 219, 178),
            hilight: Color::rgb(214, 93, 14),
            hilight_text: Color::rgb(0, 0, 0),
            gray_text: Color::rgb(146, 131, 116),
            menu: Color::rgb(60, 56, 54),
            menu_text: Color::rgb(235, 219, 178),
            menu_band: Color::rgb(214, 93, 14),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(254, 128, 25),
            menu_band_text: Color::rgb(0, 0, 0),
            desktop_text: Color::rgb(235, 219, 178),
            info_bk: Color::rgb(80, 73, 69),
            info_text: Color::rgb(235, 219, 178),
            hot_light: Color::rgb(254, 128, 25),
            menu_hilight: Color::rgb(214, 93, 14),
            menu_bar: Color::rgb(60, 56, 54),
        },
    ),
    (
        "High Contrast #1",
        ColorScheme {
            active_title: Color::rgb(0, 0, 255),
            gradient_active_title: Color::rgb(0, 0, 255),
            inactive_title: Color::rgb(0, 255, 255),
            gradient_inactive_title: Color::rgb(0, 0, 0),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(0, 0, 0),
            button_face: Color::rgb(0, 0, 0),
            button_hilight: Color::rgb(127, 127, 127),
            button_light: Color::rgb(0, 0, 0),
            button_shadow: Color::rgb(0, 0, 0),
            button_dk_shadow: Color::rgb(127, 127, 127),
            button_text: Color::rgb(255, 255, 255),
            background: Color::rgb(0, 0, 0),
            window: Color::rgb(0, 0, 0),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(255, 255, 255),
            hilight: Color::rgb(0, 0, 255),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(128, 128, 128),
            menu: Color::rgb(0, 0, 0),
            menu_text: Color::rgb(255, 255, 255),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(0, 0, 0),
            info_text: Color::rgb(255, 255, 255),
            hot_light: Color::rgb(216, 112, 216),
            menu_hilight: Color::rgb(0, 0, 255),
            menu_bar: Color::rgb(0, 0, 0),
        },
    ),
    (
        "High Contrast #2",
        ColorScheme {
            active_title: Color::rgb(0, 255, 255),
            gradient_active_title: Color::rgb(0, 255, 255),
            inactive_title: Color::rgb(0, 0, 255),
            gradient_inactive_title: Color::rgb(0, 0, 0),
            title_text: Color::rgb(0, 0, 0),
            inactive_title_text: Color::rgb(255, 255, 255),
            button_face: Color::rgb(0, 0, 0),
            button_hilight: Color::rgb(127, 127, 127),
            button_light: Color::rgb(0, 0, 0),
            button_shadow: Color::rgb(0, 0, 0),
            button_dk_shadow: Color::rgb(127, 127, 127),
            button_text: Color::rgb(0, 255, 0),
            background: Color::rgb(0, 0, 0),
            window: Color::rgb(0, 0, 0),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 255, 0),
            hilight: Color::rgb(0, 255, 255),
            hilight_text: Color::rgb(0, 0, 0),
            gray_text: Color::rgb(128, 128, 128),
            menu: Color::rgb(0, 0, 0),
            menu_text: Color::rgb(0, 255, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(0, 0, 0),
            info_text: Color::rgb(0, 255, 0),
            hot_light: Color::rgb(216, 112, 216),
            menu_hilight: Color::rgb(0, 255, 255),
            menu_bar: Color::rgb(0, 0, 0),
        },
    ),
    (
        "High Contrast Black",
        ColorScheme {
            active_title: Color::rgb(128, 0, 128),
            gradient_active_title: Color::rgb(128, 0, 128),
            inactive_title: Color::rgb(0, 128, 0),
            gradient_inactive_title: Color::rgb(0, 0, 0),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(255, 255, 255),
            button_face: Color::rgb(0, 0, 0),
            button_hilight: Color::rgb(127, 127, 127),
            button_light: Color::rgb(0, 0, 0),
            button_shadow: Color::rgb(0, 0, 0),
            button_dk_shadow: Color::rgb(127, 127, 127),
            button_text: Color::rgb(255, 255, 255),
            background: Color::rgb(0, 0, 0),
            window: Color::rgb(0, 0, 0),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(255, 255, 255),
            hilight: Color::rgb(128, 0, 128),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(128, 128, 128),
            menu: Color::rgb(0, 0, 0),
            menu_text: Color::rgb(255, 255, 255),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(0, 0, 0),
            info_text: Color::rgb(255, 255, 255),
            hot_light: Color::rgb(216, 112, 216),
            menu_hilight: Color::rgb(128, 0, 128),
            menu_bar: Color::rgb(0, 0, 0),
        },
    ),
    (
        "High Contrast White",
        ColorScheme {
            active_title: Color::rgb(0, 0, 0),
            gradient_active_title: Color::rgb(0, 0, 0),
            inactive_title: Color::rgb(255, 255, 255),
            gradient_inactive_title: Color::rgb(255, 255, 255),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(0, 0, 0),
            button_face: Color::rgb(255, 255, 255),
            button_hilight: Color::rgb(255, 255, 255),
            button_light: Color::rgb(255, 255, 255),
            button_shadow: Color::rgb(170, 170, 170),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(255, 255, 255),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(0, 0, 0),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(128, 128, 128),
            menu: Color::rgb(255, 255, 255),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(0, 0, 0),
            info_bk: Color::rgb(255, 255, 255),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 0),
            menu_hilight: Color::rgb(0, 0, 0),
            menu_bar: Color::rgb(255, 255, 255),
        },
    ),
    (
        "Lilac",
        ColorScheme {
            active_title: Color::rgb(90, 78, 177),
            gradient_active_title: Color::rgb(182, 143, 203),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(184, 180, 208),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(255, 255, 255),
            button_face: Color::rgb(174, 168, 217),
            button_hilight: Color::rgb(216, 213, 236),
            button_light: Color::rgb(174, 168, 217),
            button_shadow: Color::rgb(90, 78, 177),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(0, 0, 0),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(90, 78, 177),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(90, 78, 177),
            menu: Color::rgb(174, 168, 217),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(90, 78, 177),
            menu_bar: Color::rgb(174, 168, 217),
        },
    ),
    (
        "Maple",
        ColorScheme {
            active_title: Color::rgb(128, 0, 0),
            gradient_active_title: Color::rgb(191, 156, 55),
            inactive_title: Color::rgb(198, 166, 70),
            gradient_inactive_title: Color::rgb(223, 199, 136),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(242, 236, 215),
            button_face: Color::rgb(230, 216, 174),
            button_hilight: Color::rgb(242, 236, 215),
            button_light: Color::rgb(230, 216, 174),
            button_shadow: Color::rgb(198, 166, 70),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(0, 0, 0),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(128, 0, 0),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(198, 166, 70),
            menu: Color::rgb(230, 216, 174),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(128, 0, 0),
            menu_bar: Color::rgb(230, 216, 174),
        },
    ),
    (
        "Marine",
        ColorScheme {
            active_title: Color::rgb(0, 0, 128),
            gradient_active_title: Color::rgb(23, 179, 191),
            inactive_title: Color::rgb(72, 144, 136),
            gradient_inactive_title: Color::rgb(120, 204, 216),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(192, 192, 192),
            button_face: Color::rgb(136, 192, 184),
            button_hilight: Color::rgb(200, 224, 216),
            button_light: Color::rgb(136, 192, 184),
            button_shadow: Color::rgb(72, 144, 136),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(44, 78, 71),
            window: Color::rgb(200, 224, 216),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(0, 0, 128),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(72, 144, 136),
            menu: Color::rgb(136, 192, 184),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(0, 0, 128),
            menu_bar: Color::rgb(136, 192, 184),
        },
    ),
    (
        "Monokai",
        ColorScheme {
            active_title: Color::rgb(249, 38, 114),
            gradient_active_title: Color::rgb(253, 151, 31),
            inactive_title: Color::rgb(62, 61, 50),
            gradient_inactive_title: Color::rgb(73, 72, 62),
            title_text: Color::rgb(0, 0, 0),
            inactive_title_text: Color::rgb(144, 144, 138),
            button_face: Color::rgb(39, 40, 34),
            button_hilight: Color::rgb(73, 72, 62),
            button_light: Color::rgb(39, 40, 34),
            button_shadow: Color::rgb(20, 21, 17),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(248, 248, 242),
            background: Color::rgb(20, 21, 17),
            window: Color::rgb(30, 31, 28),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(248, 248, 242),
            hilight: Color::rgb(249, 38, 114),
            hilight_text: Color::rgb(0, 0, 0),
            gray_text: Color::rgb(117, 113, 94),
            menu: Color::rgb(39, 40, 34),
            menu_text: Color::rgb(248, 248, 242),
            menu_band: Color::rgb(249, 38, 114),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(253, 151, 31),
            menu_band_text: Color::rgb(0, 0, 0),
            desktop_text: Color::rgb(248, 248, 242),
            info_bk: Color::rgb(62, 61, 50),
            info_text: Color::rgb(248, 248, 242),
            hot_light: Color::rgb(253, 151, 31),
            menu_hilight: Color::rgb(249, 38, 114),
            menu_bar: Color::rgb(39, 40, 34),
        },
    ),
    (
        "Night Owl",
        ColorScheme {
            active_title: Color::rgb(126, 87, 194),
            gradient_active_title: Color::rgb(199, 146, 234),
            inactive_title: Color::rgb(18, 45, 66),
            gradient_inactive_title: Color::rgb(29, 59, 83),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(95, 126, 151),
            button_face: Color::rgb(11, 41, 66),
            button_hilight: Color::rgb(29, 59, 83),
            button_light: Color::rgb(11, 41, 66),
            button_shadow: Color::rgb(1, 14, 26),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(214, 222, 235),
            background: Color::rgb(1, 14, 26),
            window: Color::rgb(1, 22, 39),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(214, 222, 235),
            hilight: Color::rgb(126, 87, 194),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(99, 119, 119),
            menu: Color::rgb(11, 41, 66),
            menu_text: Color::rgb(214, 222, 235),
            menu_band: Color::rgb(126, 87, 194),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(199, 146, 234),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(214, 222, 235),
            info_bk: Color::rgb(11, 37, 58),
            info_text: Color::rgb(214, 222, 235),
            hot_light: Color::rgb(199, 146, 234),
            menu_hilight: Color::rgb(126, 87, 194),
            menu_bar: Color::rgb(11, 41, 66),
        },
    ),
    (
        "Nord",
        ColorScheme {
            active_title: Color::rgb(94, 129, 172),
            gradient_active_title: Color::rgb(136, 192, 208),
            inactive_title: Color::rgb(67, 76, 94),
            gradient_inactive_title: Color::rgb(76, 86, 106),
            title_text: Color::rgb(0, 0, 0),
            inactive_title_text: Color::rgb(216, 222, 233),
            button_face: Color::rgb(59, 66, 82),
            button_hilight: Color::rgb(76, 86, 106),
            button_light: Color::rgb(59, 66, 82),
            button_shadow: Color::rgb(36, 41, 51),
            button_dk_shadow: Color::rgb(25, 28, 34),
            button_text: Color::rgb(236, 239, 244),
            background: Color::rgb(36, 41, 51),
            window: Color::rgb(46, 52, 64),
            window_frame: Color::rgb(25, 28, 34),
            window_text: Color::rgb(236, 239, 244),
            hilight: Color::rgb(94, 129, 172),
            hilight_text: Color::rgb(0, 0, 0),
            gray_text: Color::rgb(135, 145, 166),
            menu: Color::rgb(59, 66, 82),
            menu_text: Color::rgb(236, 239, 244),
            menu_band: Color::rgb(94, 129, 172),
            menu_band_top: Color::rgb(25, 28, 34),
            gradient_menu_band: Color::rgb(136, 192, 208),
            menu_band_text: Color::rgb(0, 0, 0),
            desktop_text: Color::rgb(236, 239, 244),
            info_bk: Color::rgb(67, 76, 94),
            info_text: Color::rgb(236, 239, 244),
            hot_light: Color::rgb(136, 192, 208),
            menu_hilight: Color::rgb(94, 129, 172),
            menu_bar: Color::rgb(59, 66, 82),
        },
    ),
    (
        "One Dark",
        ColorScheme {
            active_title: Color::rgb(82, 139, 255),
            gradient_active_title: Color::rgb(97, 175, 239),
            inactive_title: Color::rgb(62, 68, 81),
            gradient_inactive_title: Color::rgb(75, 82, 99),
            title_text: Color::rgb(0, 0, 0),
            inactive_title_text: Color::rgb(157, 165, 180),
            button_face: Color::rgb(40, 44, 52),
            button_hilight: Color::rgb(62, 68, 81),
            button_light: Color::rgb(40, 44, 52),
            button_shadow: Color::rgb(24, 26, 31),
            button_dk_shadow: Color::rgb(16, 18, 21),
            button_text: Color::rgb(171, 178, 191),
            background: Color::rgb(24, 26, 31),
            window: Color::rgb(33, 37, 43),
            window_frame: Color::rgb(16, 18, 21),
            window_text: Color::rgb(171, 178, 191),
            hilight: Color::rgb(82, 139, 255),
            hilight_text: Color::rgb(0, 0, 0),
            gray_text: Color::rgb(114, 121, 134),
            menu: Color::rgb(40, 44, 52),
            menu_text: Color::rgb(171, 178, 191),
            menu_band: Color::rgb(82, 139, 255),
            menu_band_top: Color::rgb(16, 18, 21),
            gradient_menu_band: Color::rgb(97, 175, 239),
            menu_band_text: Color::rgb(0, 0, 0),
            desktop_text: Color::rgb(171, 178, 191),
            info_bk: Color::rgb(44, 49, 58),
            info_text: Color::rgb(171, 178, 191),
            hot_light: Color::rgb(97, 175, 239),
            menu_hilight: Color::rgb(82, 139, 255),
            menu_bar: Color::rgb(40, 44, 52),
        },
    ),
    (
        "Plum",
        ColorScheme {
            active_title: Color::rgb(72, 64, 96),
            gradient_active_title: Color::rgb(159, 131, 183),
            inactive_title: Color::rgb(120, 96, 88),
            gradient_inactive_title: Color::rgb(168, 152, 119),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(168, 152, 144),
            button_face: Color::rgb(168, 152, 144),
            button_hilight: Color::rgb(216, 208, 200),
            button_light: Color::rgb(168, 152, 144),
            button_shadow: Color::rgb(120, 96, 88),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(64, 40, 64),
            window: Color::rgb(216, 208, 200),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(72, 64, 96),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(120, 96, 88),
            menu: Color::rgb(168, 152, 144),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(72, 64, 96),
            menu_bar: Color::rgb(168, 152, 144),
        },
    ),
    (
        "Pumpkin",
        ColorScheme {
            active_title: Color::rgb(215, 165, 47),
            gradient_active_title: Color::rgb(224, 204, 136),
            inactive_title: Color::rgb(160, 160, 164),
            gradient_inactive_title: Color::rgb(208, 204, 144),
            title_text: Color::rgb(0, 0, 0),
            inactive_title_text: Color::rgb(245, 234, 207),
            button_face: Color::rgb(236, 213, 157),
            button_hilight: Color::rgb(245, 234, 207),
            button_light: Color::rgb(236, 213, 157),
            button_shadow: Color::rgb(215, 165, 47),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(66, 0, 66),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(128, 0, 128),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(215, 165, 47),
            menu: Color::rgb(236, 213, 157),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(128, 0, 128),
            menu_bar: Color::rgb(236, 213, 157),
        },
    ),
    (
        "Rainy Day",
        ColorScheme {
            active_title: Color::rgb(79, 101, 125),
            gradient_active_title: Color::rgb(128, 180, 208),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(176, 188, 208),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(193, 204, 217),
            button_face: Color::rgb(131, 153, 177),
            button_hilight: Color::rgb(193, 204, 217),
            button_light: Color::rgb(131, 153, 177),
            button_shadow: Color::rgb(79, 101, 125),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(0, 0, 0),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(79, 101, 125),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(79, 101, 125),
            menu: Color::rgb(131, 153, 177),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(79, 101, 125),
            menu_bar: Color::rgb(131, 153, 177),
        },
    ),
    (
        "Red, White, and Blue",
        ColorScheme {
            active_title: Color::rgb(128, 0, 0),
            gradient_active_title: Color::rgb(0, 16, 168),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(186, 190, 201),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(192, 192, 192),
            button_face: Color::rgb(192, 192, 192),
            button_hilight: Color::rgb(255, 255, 255),
            button_light: Color::rgb(192, 192, 192),
            button_shadow: Color::rgb(128, 128, 128),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(0, 0, 66),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(128, 0, 0),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(128, 128, 128),
            menu: Color::rgb(192, 192, 192),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(128, 0, 0),
            menu_bar: Color::rgb(192, 192, 192),
        },
    ),
    (
        "Rose",
        ColorScheme {
            active_title: Color::rgb(159, 96, 112),
            gradient_active_title: Color::rgb(216, 204, 208),
            inactive_title: Color::rgb(160, 160, 164),
            gradient_inactive_title: Color::rgb(208, 212, 208),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(125, 125, 125),
            button_face: Color::rgb(207, 175, 183),
            button_hilight: Color::rgb(231, 216, 220),
            button_light: Color::rgb(207, 175, 183),
            button_shadow: Color::rgb(159, 96, 112),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(128, 128, 128),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(159, 96, 112),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(159, 96, 112),
            menu: Color::rgb(207, 175, 183),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(159, 96, 112),
            menu_bar: Color::rgb(207, 175, 183),
        },
    ),
    (
        "Slate",
        ColorScheme {
            active_title: Color::rgb(80, 120, 142),
            gradient_active_title: Color::rgb(136, 183, 215),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(159, 188, 200),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(192, 192, 192),
            button_face: Color::rgb(157, 185, 200),
            button_hilight: Color::rgb(206, 220, 227),
            button_light: Color::rgb(157, 185, 200),
            button_shadow: Color::rgb(85, 128, 151),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(65, 65, 65),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(80, 120, 142),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(85, 128, 151),
            menu: Color::rgb(157, 185, 200),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(80, 120, 142),
            menu_bar: Color::rgb(157, 185, 200),
        },
    ),
    (
        "Spruce",
        ColorScheme {
            active_title: Color::rgb(74, 126, 84),
            gradient_active_title: Color::rgb(151, 200, 232),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(167, 204, 176),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(208, 227, 211),
            button_face: Color::rgb(162, 200, 169),
            button_hilight: Color::rgb(208, 227, 211),
            button_light: Color::rgb(162, 200, 169),
            button_shadow: Color::rgb(89, 151, 100),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(33, 63, 33),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(74, 126, 84),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(89, 151, 100),
            menu: Color::rgb(162, 200, 169),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(74, 126, 84),
            menu_bar: Color::rgb(162, 200, 169),
        },
    ),
    (
        "Storm",
        ColorScheme {
            active_title: Color::rgb(127, 0, 128),
            gradient_active_title: Color::rgb(55, 139, 176),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(167, 172, 167),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(192, 192, 192),
            button_face: Color::rgb(192, 192, 192),
            button_hilight: Color::rgb(255, 255, 255),
            button_light: Color::rgb(192, 192, 192),
            button_shadow: Color::rgb(128, 128, 128),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(0, 0, 0),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(127, 0, 128),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(128, 128, 128),
            menu: Color::rgb(192, 192, 192),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(127, 0, 128),
            menu_bar: Color::rgb(192, 192, 192),
        },
    ),
    (
        "Teal",
        ColorScheme {
            active_title: Color::rgb(0, 128, 128),
            gradient_active_title: Color::rgb(0, 203, 215),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(151, 200, 184),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(255, 251, 240),
            button_face: Color::rgb(192, 192, 192),
            button_hilight: Color::rgb(255, 255, 255),
            button_light: Color::rgb(192, 192, 192),
            button_shadow: Color::rgb(128, 128, 128),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(0, 64, 64),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(0, 128, 128),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(128, 128, 128),
            menu: Color::rgb(192, 192, 192),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(0, 128, 128),
            menu_bar: Color::rgb(192, 192, 192),
        },
    ),
    (
        "Tokyo Night",
        ColorScheme {
            active_title: Color::rgb(61, 89, 161),
            gradient_active_title: Color::rgb(122, 162, 247),
            inactive_title: Color::rgb(65, 72, 104),
            gradient_inactive_title: Color::rgb(86, 95, 137),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(169, 177, 214),
            button_face: Color::rgb(36, 40, 59),
            button_hilight: Color::rgb(65, 72, 104),
            button_light: Color::rgb(36, 40, 59),
            button_shadow: Color::rgb(22, 22, 30),
            button_dk_shadow: Color::rgb(15, 15, 20),
            button_text: Color::rgb(192, 202, 245),
            background: Color::rgb(22, 22, 30),
            window: Color::rgb(26, 27, 38),
            window_frame: Color::rgb(15, 15, 20),
            window_text: Color::rgb(192, 202, 245),
            hilight: Color::rgb(61, 89, 161),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(115, 122, 162),
            menu: Color::rgb(36, 40, 59),
            menu_text: Color::rgb(192, 202, 245),
            menu_band: Color::rgb(61, 89, 161),
            menu_band_top: Color::rgb(15, 15, 20),
            gradient_menu_band: Color::rgb(122, 162, 247),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(192, 202, 245),
            info_bk: Color::rgb(41, 46, 66),
            info_text: Color::rgb(192, 202, 245),
            hot_light: Color::rgb(122, 162, 247),
            menu_hilight: Color::rgb(61, 89, 161),
            menu_bar: Color::rgb(36, 40, 59),
        },
    ),
    (
        "Wheat",
        ColorScheme {
            active_title: Color::rgb(120, 120, 0),
            gradient_active_title: Color::rgb(200, 176, 72),
            inactive_title: Color::rgb(188, 188, 65),
            gradient_inactive_title: Color::rgb(184, 184, 128),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(255, 255, 255),
            button_face: Color::rgb(222, 222, 160),
            button_hilight: Color::rgb(238, 238, 208),
            button_light: Color::rgb(222, 222, 160),
            button_shadow: Color::rgb(188, 188, 65),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(0, 64, 29),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(120, 120, 0),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(188, 188, 65),
            menu: Color::rgb(222, 222, 160),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(120, 120, 0),
            menu_bar: Color::rgb(222, 222, 160),
        },
    ),
    (
        "Reprise Classic",
        ColorScheme {
            active_title: Color::rgb(0, 0, 128),
            gradient_active_title: Color::rgb(15, 132, 208),
            inactive_title: Color::rgb(128, 128, 128),
            gradient_inactive_title: Color::rgb(181, 181, 181),
            title_text: Color::rgb(255, 255, 255),
            inactive_title_text: Color::rgb(192, 192, 192),
            button_face: Color::rgb(192, 192, 192),
            button_hilight: Color::rgb(255, 255, 255),
            button_light: Color::rgb(192, 192, 192),
            button_shadow: Color::rgb(128, 128, 128),
            button_dk_shadow: Color::rgb(0, 0, 0),
            button_text: Color::rgb(0, 0, 0),
            background: Color::rgb(58, 110, 165),
            window: Color::rgb(255, 255, 255),
            window_frame: Color::rgb(0, 0, 0),
            window_text: Color::rgb(0, 0, 0),
            hilight: Color::rgb(0, 0, 128),
            hilight_text: Color::rgb(255, 255, 255),
            gray_text: Color::rgb(128, 128, 128),
            menu: Color::rgb(192, 192, 192),
            menu_text: Color::rgb(0, 0, 0),
            menu_band: Color::rgb(0, 0, 128),
            menu_band_top: Color::rgb(0, 0, 0),
            gradient_menu_band: Color::rgb(0, 0, 255),
            menu_band_text: Color::rgb(255, 255, 255),
            desktop_text: Color::rgb(255, 255, 255),
            info_bk: Color::rgb(255, 255, 225),
            info_text: Color::rgb(0, 0, 0),
            hot_light: Color::rgb(0, 0, 128),
            menu_hilight: Color::rgb(0, 0, 128),
            menu_bar: Color::rgb(192, 192, 192),
        },
    ),
    ("Reprise Standard", ColorScheme::DEFAULT),
];

pub fn names() -> impl Iterator<Item = &'static str> {
    SCHEMES.iter().map(|(n, _)| *n)
}

pub fn scheme(name: &str) -> Option<ColorScheme> {
    SCHEMES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, c)| c.clone())
}

pub fn name_of(cs: &ColorScheme) -> Option<&'static str> {
    SCHEMES.iter().find(|(_, c)| c == cs).map(|(n, _)| *n)
}

/// Whether `cs` is one of the High Contrast schemes, in which art drops its own colours for the
/// scheme's. A High Contrast scheme with a `[colors]` override no longer counts.
pub fn is_high_contrast(cs: &ColorScheme) -> bool {
    SCHEMES
        .iter()
        .any(|(n, c)| n.starts_with("High Contrast") && c == cs)
}

/// The colour of a 1 px line that stands alone on `cs`'s face or window: its shadow, which a High
/// Contrast scheme has at or near its face, so there the text colour.
pub fn line(cs: &ColorScheme) -> Color {
    match is_high_contrast(cs) {
        true => cs.button_text,
        false => cs.button_shadow,
    }
}

/// The colour of a title or line on the dark dim over the screen: the highlight's text, and under
/// High Contrast, where that may be black, the lighter of it and the button text.
pub fn on_dim(cs: &ColorScheme) -> Color {
    match is_high_contrast(cs) && cs.button_text.luminance() > cs.hilight_text.luminance() {
        true => cs.button_text,
        false => cs.hilight_text,
    }
}

/// High Contrast Black and White as Classic and as Glass wear them.
#[cfg(test)]
pub(crate) fn high_contrast_themes() -> Vec<(String, crate::theme::Theme)> {
    use crate::glass::{Settings, contrast::Contrast};
    use crate::interface::Interface;
    use crate::interfaces::theme_with;
    use crate::theme::Theme;
    [Contrast::Black, Contrast::White]
        .into_iter()
        .flat_map(|k| {
            let classic = Theme {
                colors: k.colors(),
                ..Theme::default()
            };
            let glass = Settings {
                contrast: Some(k),
                ..Settings::default()
            };
            let glass = theme_with(Interface::Glass, crate::blue::Variant::Blue, false, &glass);
            [
                (format!("Classic {k:?}"), classic),
                (format!("Glass {k:?}"), glass),
            ]
        })
        .collect()
}

/// Glass and Onyx in each High Contrast scheme.
#[cfg(test)]
pub(crate) fn high_contrast_glass() -> Vec<(String, crate::theme::Theme)> {
    use crate::glass::{Settings, Style, contrast::Contrast};
    use crate::interface::Interface;
    [Style::Glass, Style::Onyx]
        .into_iter()
        .flat_map(|style| Contrast::ALL.map(|k| (style, k)))
        .map(|(style, k)| {
            let g = Settings {
                style,
                contrast: Some(k),
                ..Settings::default()
            };
            let theme =
                crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
            (format!("{style:?} {k:?}"), theme)
        })
        .collect()
}

/// Whether `argb` is one of `cs`'s colours or a blend of two of them, as an anti-aliased edge
/// between them is.
#[cfg(test)]
pub(crate) fn in_scheme(cs: &ColorScheme, argb: u32) -> bool {
    let inks: Vec<Color> = cs.pairs().into_iter().map(|(_, c)| c).collect();
    let ch = |v: u32, k: u32| f64::from((v >> k) & 0xFF);
    let p = [16, 8, 0].map(|k| ch(argb, k));
    inks.iter()
        .flat_map(|a| inks.iter().map(move |b| (a, b)))
        .any(|(a, b)| {
            let (a, b) = (
                [a.r, a.g, a.b].map(f64::from),
                [b.r, b.g, b.b].map(f64::from),
            );
            let d: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
            let len = d.iter().map(|v| v * v).sum::<f64>();
            let t = if len == 0.0 {
                0.0
            } else {
                ((0..3).map(|i| (p[i] - a[i]) * d[i]).sum::<f64>() / len).clamp(0.0, 1.0)
            };
            (0..3)
                .map(|i| (p[i] - a[i] - t * d[i]).powi(2))
                .sum::<f64>()
                <= 4.0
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
        assert_eq!(names().count(), 32);
        assert_eq!(SCHEMES.len(), 32);
        assert_eq!(names().next(), Some("Ayu Dark"));
        assert!(scheme("Nonexistent").is_none());
        let brick = scheme("Brick").unwrap();
        assert_eq!(brick.active_title, Color::rgb(128, 0, 0));
        assert_eq!(brick.background, Color::rgb(66, 0, 0));
    }

    fn text_colours(name: &str) -> [Color; 7] {
        let cs = scheme(name).unwrap();
        [
            cs.title_text,
            cs.inactive_title_text,
            cs.hilight_text,
            cs.menu_text,
            cs.gray_text,
            cs.window_text,
            cs.button_text,
        ]
    }

    const WHITE: Color = Color::rgb(255, 255, 255);
    const BLACK: Color = Color::rgb(0, 0, 0);

    #[test]
    fn eggplant_text_is_white_on_teal_and_black_on_the_face() {
        let teal = Color::rgb(88, 128, 120);
        assert_eq!(
            text_colours("Eggplant"),
            [WHITE, teal, WHITE, BLACK, teal, BLACK, BLACK]
        );
    }

    #[test]
    fn lilac_text_is_white_on_violet_and_black_in_windows() {
        let violet = Color::rgb(90, 78, 177);
        assert_eq!(
            text_colours("Lilac"),
            [WHITE, WHITE, WHITE, BLACK, violet, BLACK, BLACK]
        );
    }

    #[test]
    fn pumpkin_text_is_black_on_the_gold_caption_and_the_tan_face() {
        assert_eq!(
            text_colours("Pumpkin"),
            [
                BLACK,
                Color::rgb(245, 234, 207),
                WHITE,
                BLACK,
                Color::rgb(215, 165, 47),
                BLACK,
                BLACK
            ]
        );
        assert_eq!(scheme("Pumpkin").unwrap().hilight, Color::rgb(128, 0, 128));
    }

    #[test]
    fn red_white_and_blue_titles_and_selection_are_white_on_maroon() {
        let grey = Color::rgb(128, 128, 128);
        assert_eq!(
            text_colours("Red, White, and Blue"),
            [
                WHITE,
                Color::rgb(192, 192, 192),
                WHITE,
                BLACK,
                grey,
                BLACK,
                BLACK
            ]
        );
    }

    #[test]
    fn rose_text_is_black_on_the_pink_face_and_in_windows() {
        assert_eq!(
            text_colours("Rose"),
            [
                WHITE,
                Color::rgb(125, 125, 125),
                WHITE,
                BLACK,
                Color::rgb(159, 96, 112),
                BLACK,
                BLACK
            ]
        );
    }

    /// The five text-on-fill pairs, each with its WCAG ratio in `cs`.
    fn text_pairs(cs: &ColorScheme) -> [(&'static str, f64); 5] {
        [
            ("hilight_text", cs.hilight_text.contrast(cs.hilight)),
            ("menu_text", cs.menu_text.contrast(cs.menu)),
            ("window_text", cs.window_text.contrast(cs.window)),
            ("button_text", cs.button_text.contrast(cs.button_face)),
            ("title_text", cs.title_text.contrast(cs.active_title)),
        ]
    }

    #[test]
    fn high_contrast_tips_wear_the_window_pair() {
        for (name, cs) in SCHEMES
            .iter()
            .filter(|(n, _)| n.starts_with("High Contrast"))
        {
            assert_eq!(
                (cs.info_bk, cs.info_text),
                (cs.window, cs.window_text),
                "{name}: the info pair is the window pair"
            );
        }
    }

    #[test]
    fn every_schemes_text_is_4_5_to_1_on_its_fill_and_high_contrast_7_to_1() {
        for (name, cs) in SCHEMES {
            let least = if name.starts_with("High Contrast") {
                7.0
            } else {
                4.5
            };
            for (what, ratio) in text_pairs(cs) {
                assert!(
                    ratio >= least,
                    "{name}: {what} is {least}:1 on its fill, got {ratio:.2}"
                );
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
            assert!(
                on_face >= 3.0,
                "{name}: gray_text is 3:1 on the face, got {on_face:.2}"
            );
            let step = cs.button_text.contrast(cs.gray_text);
            assert!(
                step >= 2.0,
                "{name}: button_text is 2:1 against gray_text, got {step:.2}"
            );
        }
    }

    #[test]
    fn every_blue_scheme_and_twins_text_is_4_5_to_1_on_its_fill() {
        for v in crate::blue::Tone::ALL {
            let cs = v.scheme().system.colors();
            for (what, ratio) in text_pairs(&cs) {
                assert!(
                    ratio >= 4.5,
                    "{v:?}: {what} is 4.5:1 on its fill, got {ratio:.2}"
                );
            }
        }
    }

    #[test]
    fn every_blue_scheme_and_twins_links_are_4_5_to_1_on_the_face() {
        for v in crate::blue::Tone::ALL {
            let cs = v.scheme().system.colors();
            let ratio = cs.hot_light.contrast(cs.button_face);
            assert!(
                ratio >= 4.5,
                "{v:?}: hot_light is 4.5:1 on the face, got {ratio:.2}"
            );
        }
    }

    #[test]
    fn glass_text_and_links_are_4_5_to_1_on_their_fill_light_and_dark() {
        use crate::glass;
        for mode in [glass::Mode::Light, glass::Mode::Dark] {
            let settings = glass::Settings {
                mode,
                ..Default::default()
            };
            let cs = crate::interfaces::theme_with(
                crate::interface::Interface::Glass,
                crate::blue::Variant::Blue,
                false,
                &settings,
            )
            .colors;
            let link = ("hot_light", cs.hot_light.contrast(cs.button_face));
            for (what, ratio) in text_pairs(&cs).into_iter().chain([link]) {
                assert!(
                    ratio >= 4.5,
                    "Glass {mode:?}: {what} is 4.5:1 on its fill, got {ratio:.2}"
                );
            }
        }
    }

    #[test]
    fn every_schemes_links_are_4_5_to_1_on_the_face_and_high_contrast_7_to_1() {
        for (name, cs) in SCHEMES {
            let least = if name.starts_with("High Contrast") {
                7.0
            } else {
                4.5
            };
            let ratio = cs.hot_light.contrast(cs.button_face);
            assert!(
                ratio >= least,
                "{name}: hot_light is {least}:1 on the face, got {ratio:.2}"
            );
        }
    }

    #[test]
    fn high_contrast_links_are_purple_on_black_and_black_on_white() {
        let purple = Color::rgb(216, 112, 216);
        for name in [
            "High Contrast #1",
            "High Contrast #2",
            "High Contrast Black",
        ] {
            assert_eq!(scheme(name).unwrap().hot_light, purple, "{name}");
        }
        assert_eq!(scheme("High Contrast White").unwrap().hot_light, BLACK);
    }

    #[test]
    fn dark_schemes_links_are_the_gradients_lighter_end() {
        for name in [
            "Ayu Dark",
            "Catppuccin Mocha",
            "Dracula",
            "GitHub Dark",
            "Gruvbox Dark",
            "Monokai",
            "Night Owl",
            "Nord",
            "One Dark",
            "Tokyo Night",
        ] {
            let cs = scheme(name).unwrap();
            assert_eq!(cs.hot_light, cs.gradient_active_title, "{name}");
        }
    }

    #[test]
    fn every_schemes_menu_slots_repeat_its_hilight_and_face() {
        for (name, cs) in SCHEMES {
            assert_eq!(cs.menu_hilight, cs.hilight, "{name}'s menu_hilight");
            assert_eq!(cs.menu_bar, cs.button_face, "{name}'s menu_bar");
        }
    }

    #[test]
    fn schemes_are_alphabetical_with_the_reprise_schemes_last() {
        let names: Vec<_> = names().collect();
        let (rest, reprise) = names.split_at(names.len() - 2);
        assert_eq!(reprise, ["Reprise Classic", "Reprise Standard"]);
        assert!(
            rest.windows(2).all(|w| w[0] < w[1]),
            "the other schemes are in alphabetical order"
        );
    }
}
