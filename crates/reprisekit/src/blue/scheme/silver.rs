use super::*;
use crate::theme::Color;

pub const SILVER: Scheme = Scheme {
    name: "silver",
    system: System {
        active_title: Color::rgb(0xBE, 0xBE, 0xBF),
        gradient_active_title: Color::rgb(0xC6, 0xC7, 0xC6),
        inactive_title: Color::rgb(0xFF, 0xFF, 0xFF),
        gradient_inactive_title: Color::rgb(0xED, 0xEE, 0xF7),
        title_text: Color::rgb(0x0D, 0x0F, 0x0F),
        inactive_title_text: Color::rgb(0xA0, 0x9F, 0x9F),
        button_face: Color::rgb(0xDF, 0xDE, 0xE3),
        button_hilight: Color::rgb(0xFF, 0xFF, 0xFF),
        button_light: Color::rgb(0xF0, 0xF0, 0xE1),
        button_shadow: Color::rgb(0x9B, 0x9B, 0x9F),
        button_dk_shadow: Color::rgb(0x6E, 0x6D, 0x62),
        button_text: Color::rgb(0x00, 0x00, 0x00),
        background: Color::rgb(0x57, 0x55, 0x65),
        window: Color::rgb(0xFF, 0xFF, 0xFF),
        window_frame: Color::rgb(0x00, 0x00, 0x00),
        window_text: Color::rgb(0x00, 0x00, 0x00),
        hilight: Color::rgb(0xB0, 0xB1, 0xBD),
        hilight_text: Color::rgb(0x00, 0x00, 0x00),
        gray_text: Color::rgb(0xAA, 0xA7, 0x96),
        menu: Color::rgb(0xFF, 0xFF, 0xFF),
        menu_text: Color::rgb(0x00, 0x00, 0x00),
        desktop_text: Color::rgb(0xFF, 0xFF, 0xFF),
        info_bk: Color::rgb(0xFD, 0xFF, 0xE0),
        info_text: Color::rgb(0x00, 0x00, 0x00),
        menu_hilight: Color::rgb(0xBA, 0xB5, 0xC5),
        menu_bar: Color::rgb(0xE0, 0xE0, 0xEA),
        hot_light: Color::rgb(0x3E, 0x5E, 0x9E),
        menu_band: Color::rgb(0x57, 0x55, 0x65),
        gradient_menu_band: Color::rgb(0x7A, 0x7A, 0x90),
        menu_band_top: Color::rgb(0x26, 0x25, 0x2E),
    },
    inks: Inks {
        title: Color::rgb(0x0D, 0x0F, 0x0F),
        title_inactive: Color::rgb(0xA0, 0x9F, 0x9F),
        title_shadow: Color::rgb(0xC6, 0xC0, 0xD0),
        start_label: Color::rgb(0xFF, 0xFF, 0xFF),
        start_shadow: Color::rgb(0x40, 0x4A, 0x10),
        bar_text: Color::rgb(0x00, 0x00, 0x00),
        task_normal: Color::rgb(0x3E, 0x3E, 0x3F),
        task_hot: Color::rgb(0x3E, 0x3E, 0x3F),
        task_checked: Color::rgb(0xFF, 0xFF, 0xFF),
        task_checked_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_pressed: Color::rgb(0xFF, 0xFF, 0xFF),
        greyed_label: Color::rgb(0x9E, 0x9F, 0x8F),
        group_label: Color::rgb(0x01, 0x3A, 0xD0),
        calendar_letters: Color::rgb(0x4D, 0x4D, 0x55),
        toolbar_pressed: Color::rgb(0xFF, 0xFF, 0xFF),
        toolbar_disabled: Color::rgb(0x9B, 0x9B, 0x9F),
        toolbar_drop_disabled: Color::rgb(0xC7, 0xC7, 0xC0),
        rebar_label: Color::rgb(0x7C, 0x7A, 0x71),
        task_title: Color::rgb(0x3D, 0x3B, 0x3B),
        task_title_hot: Color::rgb(0x7B, 0x7A, 0x79),
        task_link: Color::rgb(0x3D, 0x3B, 0x3B),
        task_link_hot: Color::rgb(0x7B, 0x7A, 0x79),
        track_tick: Color::rgb(0x9E, 0x9F, 0x8F),
        workspace: Color::rgb(0x9B, 0x9B, 0x9F),
    },
    metrics: Metrics {
        frame: 4,
        dialog_frame: 3,
        caption_height: 30,
        dialog_caption_height: 29,
        max_caption_height: 26,
        caption_left: 28,
        caption_right: 36,
        caption_button: 21,
        caption_button_gap: 2,
        caption_button_right: 2,
        title_px: 13,
        bottom_corner: 5,
        taskbar_height: 30,
        start_left: 10,
        start_middle: 67,
        start_right: 20,
        task_height: 25,
        task_left: 13,
        task_right: 4,
        tray_edge: 3,
        dialog_drop: DialogDrop { left: 2, right: 1, bottom: 1, caption: 11 },
        radii: Radii { caption: 7.5, tab_item: 3.0, task_group_header: 3.5 },
    },
    caption: FrameFaces {
        normal: Face {
            rim: Color::rgb(0x65, 0x64, 0x7B),
            inner: Color::rgb(0xBA, 0xBA, 0xCB),
            down: stops![0.0167: 0x65647B, 0.05: 0xA7A5BD, 0.0833: 0xFFFFFF, 0.1167: 0xD6D6E1,
                0.15: 0xBBBACF, 0.1833: 0xA7A5BD, 0.2167: 0xA3A0BC, 0.3167: 0xAFB0C6,
                0.55: 0xC2C4D4, 0.8833: 0xFFFFFF, 0.9167: 0xE3E2E2, 0.95: 0xBABACB,
                0.9833: 0x767490],
            across: stops![0.0075: 0x65647B, 0.0224: 0xCECDD9, 0.1119: 0xBDBFD0, 0.8881: 0xBDBFD0,
                0.9478: 0xC2C5D4, 0.9776: 0xCECDD9, 0.9925: 0x65647B],
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xB8, 0xB8, 0xC3),
            inner: Color::rgb(0xE9, 0xEC, 0xF5),
            down: stops![0.0167: 0xB8B8C3, 0.05: 0xEBEDF6, 0.0833: 0xFFFFFF, 0.1167: 0xEBEDF6,
                0.1833: 0xD6D6E2, 0.4167: 0xDDDDE9, 0.75: 0xFAFCFB, 0.9167: 0xFDFFFD,
                0.95: 0xE9ECF5, 0.9833: 0xCBC9D8],
            across: stops![0.0075: 0xB8B8C3, 0.0224: 0xE9ECF5, 0.0821: 0xE6E7ED, 0.9179: 0xE6E7ED,
                0.9776: 0xE9ECF5, 0.9925: 0xB8B8C3],
            ..Face::BLANK
        },
    },
    max_caption: FrameFaces {
        normal: Face {
            down: stops![0.0192: 0x65647B, 0.0577: 0xEEEEF6, 0.0962: 0xBBBACF, 0.1346: 0xA7A5BD,
                0.1731: 0xA3A0BC, 0.5192: 0xC2C4D4, 0.8654: 0xFFFFFF, 0.9038: 0xE3E2E2,
                0.9423: 0xBABACB, 0.9808: 0x767490],
            across: stops![0.0075: 0x65647B, 0.0224: 0xBAB8CB, 0.2612: 0xBDBFD0, 0.9627: 0xBDBBCE,
                0.9776: 0xBAB8CB, 0.9925: 0x65647B],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.0192: 0xC8C7D6, 0.0577: 0xEBEDF6, 0.0962: 0xFFFFFF, 0.1346: 0xEBEDF6,
                0.2115: 0xD6D6E2, 0.4423: 0xDDDDE9, 0.9038: 0xFDFFFD, 0.9423: 0xE9ECF5,
                0.9808: 0xCBC9D8],
            across: stops![0.0075: 0xC8C7D6, 0.0224: 0xE9ECF5, 0.2612: 0xE6E7ED, 0.9776: 0xE9ECF5,
                0.9925: 0xC8C7D6],
            ..Face::BLANK
        },
    },
    frame_left: FrameFaces {
        normal: Face {
            across: stops![ramps::FRAME_LEFT_NORMAL_ACROSS; 0x65647B, 0xFBFDFD, 0xA6A6B9, 0x65647B],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0xC8C7D6, 0.375: 0xFDFFFD, 0.625: 0xE5E8E3, 0.875: 0xC8C7D6],
            ..Face::BLANK
        },
    },
    frame_right: FrameFaces {
        normal: Face {
            across: stops![0.125: 0x65647B, 0.375: 0xA6A6B9, 0.625: 0xFBFDFD, 0.875: 0x65647B],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0xC8C7D6, 0.375: 0xE5E8E3, 0.625: 0xFBFDFD, 0.875: 0xC8C7D6],
            ..Face::BLANK
        },
    },
    frame_bottom: FrameFaces {
        normal: Face {
            down: stops![0.125: 0x65647B, 0.375: 0xA6A6B9, 0.625: 0xFBFDFD, 0.875: 0x65647B],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.125: 0xC8C7D6, 0.375: 0xE9ECF5, 0.625: 0xFBFDFD, 0.875: 0xC8C7D6],
            ..Face::BLANK
        },
    },
    min_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x69, 0x71, 0x8C),
            down: stops![0.0238: 0x69718C, 0.0714: 0xFFFFFF, 0.2143: 0xDFDEE9, 0.5476: 0xC6C7D8,
                0.8333: 0xA5A5C0, 0.881: 0x999ABC, 0.9286: 0x8284AE, 0.9762: 0x69718C],
            across: stops![0.0238: 0x69718C, 0.0714: 0xC6C6DA, 0.1667: 0xC6C7D8, 0.2143: 0xD2D1E0,
                0.5476: 0xCDCEDD, 0.5952: 0xC6C7D8, 0.9286: 0xC6C6DA, 0.9762: 0x69718C],
            mark: Some(Color::rgb(0x25, 0x24, 0x34)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x5D, 0x66, 0x82),
            down: stops![0.0238: 0x5D6682, 0.0714: 0xFFFFFF, 0.1667: 0xFFFFFF, 0.4048: 0xEAE9F8,
                0.5952: 0xD4D5E8, 0.8333: 0xAEAECC, 0.881: 0x9FA0C4, 0.9286: 0x8183AF,
                0.9762: 0x5D6682],
            across: stops![0.0238: 0x5D6682, 0.0714: 0xDBDBEF, 0.1667: 0xDADBEC, 0.2143: 0xEAE9F9,
                0.5476: 0xE6E6F6, 0.5952: 0xDADBEC, 0.9286: 0xDBDBEF, 0.9762: 0x5D6682],
            mark: Some(Color::rgb(0x25, 0x24, 0x34)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x4D, 0x55, 0x6C),
            down: stops![0.0238: 0x4D556C, 0.0714: 0xECE8F8, 0.119: 0x8A8CAC, 0.1667: 0x999AB3,
                0.4524: 0xBDBED1, 0.6429: 0xC5C4DA, 0.7857: 0xD8D6E8, 0.881: 0xFEFCFF,
                0.9286: 0xFFFFFF, 0.9762: 0x4D556C],
            across: stops![0.0238: 0x4D556C, 0.0714: 0xBBBBD2, 0.119: 0xBEBED3, 0.9286: 0xBBBBD2,
                0.9762: 0x4D556C],
            mark: Some(Color::rgb(0x25, 0x24, 0x34)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xA7, 0xAA, 0xB7),
            down: stops![0.0238: 0xA7AAB7, 0.0714: 0xFFFFFF, 0.119: 0xF3F2F7, 0.2143: 0xE8E7EE,
                0.5476: 0xDBDDE4, 0.7857: 0xCDCCD9, 0.9286: 0xBBBBD1, 0.9762: 0xA7AAB7],
            across: stops![0.0238: 0xA7AAB7, 0.0714: 0xD9D9E3, 0.2143: 0xE2E2E8, 0.9286: 0xD9D9E3,
                0.9762: 0xA7AAB7],
            mark: Some(Color::rgb(0x92, 0x91, 0x9A)),
            ..Face::BLANK
        },
    },
    close_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0xA2, 0x38, 0x3D),
            down: stops![0.0238: 0xA2383D, 0.0714: 0xFAECB4, 0.119: 0xF2BA9B, 0.1667: 0xF1AD93,
                0.2143: 0xEA8B7D, 0.2619: 0xE8786F, 0.8333: 0xCC5655, 0.881: 0xC55153,
                0.9286: 0xA63B4E, 0.9762: 0xA2383D],
            across: stops![0.0238: 0xA2383D, 0.0714: 0xD66660, 0.1667: 0xDF6961, 0.3095: 0xDD6963,
                0.3571: 0xD35B58, 0.6429: 0xD35B58, 0.6905: 0xDD6963, 0.8333: 0xDF6961,
                0.9286: 0xD66660, 0.9762: 0xA2383D],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xBA, 0x44, 0x3A),
            down: stops![0.0238: 0xBA443A, 0.0714: 0xFAECB4, 0.119: 0xFFCEA1, 0.1667: 0xFFC599,
                0.2619: 0xFF9378, 0.3095: 0xFE8E6D, 0.5952: 0xF77F64, 0.6905: 0xEF725C,
                0.8333: 0xE66B58, 0.881: 0xDE6453, 0.9286: 0xBF3D42, 0.9762: 0xBA443A],
            across: stops![0.0238: 0xBA443A, 0.0714: 0xF27E63, 0.2143: 0xFB8365, 0.3095: 0xF98166,
                0.3571: 0xEF735B, 0.5: 0xF47A60, 0.6429: 0xEF735B, 0.6905: 0xF98166,
                0.8333: 0xFB8264, 0.9286: 0xF27E63, 0.9762: 0xBA443A],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xBA, 0x44, 0x3A),
            down: stops![0.0238: 0xBA443A, 0.0714: 0xBF3D42, 0.119: 0xFAECB4, 0.1667: 0xEA6C58,
                0.2619: 0xEA6E59, 0.4048: 0xF57964, 0.5: 0xFD8262, 0.6905: 0xFE8E6D,
                0.7381: 0xFF967A, 0.8333: 0xFFC89E, 0.881: 0xFFCEA1, 0.9286: 0xF9ECB4,
                0.9762: 0xBA443A],
            across: stops![0.0238: 0xBA443A, 0.0714: 0xF27E63, 0.1667: 0xFA8464, 0.3571: 0xF98264,
                0.4048: 0xFA8E6D, 0.5: 0xF98569, 0.5952: 0xFA8E6D, 0.6429: 0xF98264,
                0.8333: 0xFA8464, 0.9286: 0xF27E63, 0.9762: 0xBA443A],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xBF, 0x8D, 0x90),
            down: stops![0.0238: 0xBF8D90, 0.0714: 0xF6F0D7, 0.119: 0xEFD6C9, 0.1667: 0xEDD1C5,
                0.2619: 0xE8B6B3, 0.8333: 0xD7A2A1, 0.881: 0xD39E9F, 0.9286: 0xC18F98,
                0.9762: 0xBF8D90],
            across: stops![0.0238: 0xBF8D90, 0.0714: 0xDDABA8, 0.1667: 0xE2ADA9, 0.3095: 0xE1ADAA,
                0.3571: 0xDBA5A3, 0.8333: 0xE2ADA9, 0.9286: 0xDDABA8, 0.9762: 0xBF8D90],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    taskbar: RestFaces {
        normal: Face {
            down: stops![0.0167: 0x7B7A97, 0.05: 0xD9DBE7, 0.0833: 0xFFFFFF, 0.1167: 0xD9DBE7,
                0.15: 0xB1B3C3, 0.1833: 0x9996AF, 0.3833: 0xA6A6BD, 0.4167: 0xAFB4B9,
                0.5167: 0xBABACB, 0.55: 0xC4C4C5, 0.5833: 0xC2C9D0, 0.6167: 0xD1CFD4,
                0.7167: 0xDEDEE0, 0.8833: 0xEBEAEB, 0.9167: 0xE2EEE2, 0.95: 0xBDC1D3,
                0.9833: 0x827F9B],
            ..Face::BLANK
        },
    },
    start_button: LitFaces {
        normal: Face {
            rim: Color::rgb(0x1C, 0x61, 0x20),
            inner: Color::rgb(0x81, 0xCC, 0x6C),
            down: stops![0.0167: 0x0A7212, 0.05: 0x81CC6C, 0.1167: 0xA9E98C, 0.15: 0xC5EAB0,
                0.1833: 0xEAEAEE, 0.2167: 0xCDEBB9, 0.2833: 0xB3E197, 0.4167: 0x5BA44E,
                0.4833: 0x509B46, 0.5833: 0x559E48, 0.7167: 0x278B29, 0.7833: 0x248A2E,
                0.85: 0x2A9342, 0.95: 0x41AF78, 0.9833: 0x1C6120],
            across: stops![0.0052: 0x60A257, 0.0155: 0x5BA450, 0.0979: 0x59A24D, 0.1082: 0x539E4A,
                0.7887: 0x539E4A, 0.799: 0x5DAD57, 0.8814: 0x5CB25D, 0.8918: 0x5CB25E,
                0.9021: 0x57A550, 0.9227: 0x68BA60, 0.933: 0x5EBC5D, 0.9433: 0x77C460,
                0.9536: 0x53A446, 0.9639: 0x389331, 0.9742: 0x298627, 0.9845: 0x2F842C,
                0.9948: 0x127411],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x11, 0x5C, 0x0F),
            down: stops![0.0167: 0x006405, 0.05: 0x7BCB5C, 0.0833: 0x93EA64, 0.1167: 0xA6FD76,
                0.15: 0xCDFFA3, 0.1833: 0xF5F5FB, 0.2167: 0xD5FFAD, 0.25: 0xCCFF93,
                0.2833: 0xB5FC81, 0.35: 0x84D35C, 0.3833: 0x68B14C, 0.4167: 0x549D40,
                0.4833: 0x479439, 0.5833: 0x4C963B, 0.6167: 0x459637, 0.6833: 0x2C881D,
                0.7167: 0x1A8214, 0.7833: 0x128016, 0.8167: 0x14821D, 0.8833: 0x218F3A,
                0.95: 0x1CD168, 0.9833: 0x115C0F],
            across: stops![0.0052: 0x5B9D4C, 0.0155: 0x549F43, 0.0876: 0x549C41, 0.1082: 0x4C963C,
                0.7887: 0x4C963C, 0.799: 0x58AA47, 0.8196: 0x59AB47, 0.8711: 0x56AE49,
                0.9021: 0x419F41, 0.9124: 0x4CA041, 0.9227: 0x54AE47, 0.933: 0x52B348,
                0.9433: 0x77CB53, 0.9536: 0x479935, 0.9639: 0x2C841F, 0.9742: 0x207C16,
                0.9845: 0x287B1E, 0.9948: 0x086A02],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x29, 0x54, 0x2B),
            down: stops![0.0167: 0x0E3010, 0.05: 0x4C6945, 0.1167: 0x8BB878, 0.15: 0xACCB9A,
                0.1833: 0xD2D2D4, 0.2167: 0xB5D0A4, 0.2833: 0x9CC586, 0.4167: 0x547D4D,
                0.4833: 0x4C7646, 0.5833: 0x507848, 0.75: 0x2A642F, 0.8167: 0x2D6534,
                0.8833: 0x376F48, 0.95: 0x3D986A, 0.9833: 0x29542B],
            across: stops![0.0052: 0x587D56, 0.1082: 0x4D7848, 0.7887: 0x4D7848, 0.799: 0x528251,
                0.8918: 0x558554, 0.9021: 0x557F51, 0.9433: 0x6A975D, 0.9536: 0x537C49,
                0.9742: 0x32642E, 0.9845: 0x346033, 0.9948: 0x1B511A],
            ..Face::BLANK
        },
    },
    task_button: TaskButtonFaces {
        normal: Face {
            down: stops![0.02: 0xA4A4AE, 0.06: 0xFFFFFF, 0.18: 0xFFFEFE, 0.54: 0xCACBDA,
                0.9: 0xC9CADA, 0.94: 0x878896, 0.98: 0x878896],
            across: stops![0.0278: 0xC2C4CB, 0.0833: 0x9192A0, 0.1389: 0xFFFFFF, 0.1944: 0xCACBDA,
                0.8611: 0xCACBDA, 0.9167: 0xFFFFFF, 0.9722: 0x9192A0],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.02: 0x667477, 0.06: 0xFFFFFF, 0.1: 0xD8D8E7, 0.34: 0xD9D9E8,
                0.54: 0xF7F6FC, 0.66: 0xFFFFFF, 0.9: 0xFFFFFF, 0.94: 0x5F6975, 0.98: 0x7A7B88],
            across: stops![0.0278: 0xC2C4CB, 0.0833: 0x5F6975, 0.1389: 0xFFFFFF, 0.1944: 0xE7E8F3,
                0.8611: 0xE7E8F3, 0.9167: 0xFFFFFF, 0.9722: 0x5F6975],
            ..Face::BLANK
        },
        checked: Face {
            down: stops![0.02: 0x5F6975, 0.06: 0x414E58, 0.1: 0x5F6775, 0.5: 0x78838C,
                0.9: 0x868E98, 0.94: 0x6A737F, 0.98: 0x6A737F],
            across: stops![0.0278: 0xC2C4CB, 0.0833: 0x5F6975, 0.1389: 0x5F6975, 0.1944: 0x727A87,
                0.8611: 0x727A87, 0.9167: 0x5F6975, 0.9722: 0x5F6975],
            ..Face::BLANK
        },
        checked_hot: Face {
            down: stops![0.02: 0x7B8693, 0.06: 0x5F6B76, 0.1: 0x7B8493, 0.5: 0x95A0A9,
                0.9: 0xA4ABB4, 0.94: 0x86909D, 0.98: 0x86909D],
            across: stops![0.0278: 0xC2C4CB, 0.0833: 0x7B8693, 0.1389: 0x7B8693, 0.1944: 0x8E97A5,
                0.8611: 0x8E97A5, 0.9167: 0x7B8693, 0.9722: 0x7B8693],
            ..Face::BLANK
        },
    },
    tray_area: RestFaces {
        normal: Face {
            down: stops![0.0167: 0xFFFFFF, 0.1167: 0xFFFEFE, 0.4167: 0xCACBDA, 0.7167: 0xC9CADA,
                0.85: 0xBABCCF, 0.9167: 0xA8A9C0, 0.9833: 0x5F5F79],
            across: stops![0.125: 0x56566A, 0.375: 0xD6D7D9, 0.625: 0xC9CADA, 0.875: 0xC9CADA],
            ..Face::BLANK
        },
    },
    push_button: PushButtonFaces {
        normal: Face {
            halo: Some((Color::rgb(0x81, 0x71, 0x4A), 29)),
            down: stops![0.0652: 0x003570, 0.1087: 0xFFFFFF, 0.3261: 0xF8FCFE, 0.4565: 0xEFF0FC,
                0.6304: 0xD8D8E7, 0.7174: 0xD5D5E6, 0.8913: 0xC5C3D6, 0.9348: 0x003570,
                0.9783: 0xFEFFFF],
            across: stops![0.02: 0x003570, 0.0333: 0xFFFFFF, 0.0467: 0xEBEDF8, 0.9533: 0xEBEDF8,
                0.9667: 0xFFFFFF, 0.98: 0x003570],
            ..Face::BLANK
        },
        hot: Face {
            halo: Some((Color::rgb(0xFF, 0xFF, 0xFF), 29)),
            down: stops![0.0652: 0x003570, 0.1087: 0xFFF2CD, 0.1522: 0xFDDD85, 0.1957: 0xFEFDFD,
                0.413: 0xF8FCFE, 0.5435: 0xEFF0FC, 0.7174: 0xD8D8E7, 0.8043: 0xD5D5E6,
                0.8478: 0xF8BB2B, 0.8913: 0xE09F00, 0.9348: 0x003570, 0.9783: 0xFFFFFF],
            across: stops![0.02: 0x003570, 0.0333: 0xFCD269, 0.0467: 0xFCD46D, 0.06: 0xF5F5FD,
                0.94: 0xF5F5FD, 0.9533: 0xFBD56E, 0.9667: 0xFCD269, 0.98: 0x003570],
            ..Face::BLANK
        },
        pressed: Face {
            halo: Some((Color::rgb(0xFF, 0xFF, 0xFF), 29)),
            down: stops![0.0652: 0x003570, 0.1087: 0xFFFFFF, 0.1522: 0xABA9BB, 0.587: 0xD9D9E4,
                0.7174: 0xF5F6FE, 0.8913: 0xFFFFFF, 0.9348: 0x003570, 0.9783: 0xFFFFFF],
            across: stops![0.02: 0x003570, 0.0333: 0xFFFFFF, 0.0467: 0xCACCD7, 0.9533: 0xCACCD7,
                0.9667: 0xFFFFFF, 0.98: 0x003570],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC2, 0xC1, 0xBD),
            halo: Some((Color::rgb(0xFF, 0xFF, 0xFF), 6)),
            down: stops![0.0652: 0xC2C1BD, 0.1087: 0xF2F0EC, 0.8913: 0xF2F0EC, 0.9348: 0xC2C1BD],
            across: stops![0.02: 0xC2C1BD, 0.0333: 0xF2F0EC, 0.9667: 0xF2F0EC, 0.98: 0xC2C1BD],
            ..Face::BLANK
        },
        default: Face {
            halo: Some((Color::rgb(0x81, 0x71, 0x4A), 29)),
            down: stops![0.0652: 0x003570, 0.1087: 0xCCE4FF, 0.1522: 0xBAD0F6, 0.1957: 0xFEFDFD,
                0.4565: 0xEFF0FC, 0.6304: 0xD8D8E7, 0.8043: 0xCCCADE, 0.8478: 0x86A6E3,
                0.8913: 0x6578EE, 0.9348: 0x003570, 0.9783: 0xFEFFFF],
            across: stops![0.02: 0x003570, 0.0333: 0x9FB9EB, 0.0467: 0xFFFFFF, 0.06: 0xEBEDF8,
                0.94: 0xEBEDF8, 0.9533: 0xFFFFFF, 0.9667: 0xA0BAEC, 0.98: 0x003570],
            ..Face::BLANK
        },
    },
    check_box: CheckBoxFaces {
        normal: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_NORMAL_DOWN; 0x1B4A7C, 0xDFDFDA, 0xF9FBF8, 0x1B4A7C],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_HOT_DOWN; 0x1B4A7C, 0xFDDB80, 0xFCD87C, 0xE6E6E3,
                0xE6E6E3, 0xF9C249, 0xF9C043, 0x1B4A7C],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_PRESSED_DOWN; 0x1B4A7C, 0xB4B5AB, 0xE5E5D5, 0x1B4A7C],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC8, 0xC7, 0xB9),
            down: stops![0.0385: 0xC8C7B9],
            ..Face::BLANK
        },
        normal_checked: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_NORMAL_CHECKED_DOWN; 0x1B4A7C, 0xDFDFDA, 0xF9FBF8,
                0x1B4A7C],
            mark: Some(Color::rgb(0x20, 0x9D, 0x26)),
            ..Face::BLANK
        },
        hot_checked: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_HOT_CHECKED_DOWN; 0x1B4A7C, 0xFDDB80, 0xFCD87C, 0xE6E6E3,
                0xE6E6E3, 0xF9C249, 0xF9C043, 0x1B4A7C],
            mark: Some(Color::rgb(0xFB, 0xD4, 0x74)),
            ..Face::BLANK
        },
        pressed_checked: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_PRESSED_CHECKED_DOWN; 0x1B4A7C, 0xB4B5AB, 0xE5E5D5,
                0x1B4A7C],
            mark: Some(Color::rgb(0x19, 0x82, 0x1D)),
            ..Face::BLANK
        },
        disabled_checked: Face {
            rim: Color::rgb(0xC8, 0xC7, 0xB9),
            down: stops![0.0385: 0xC8C7B9],
            mark: Some(Color::rgb(0xC8, 0xC7, 0xB9)),
            ..Face::BLANK
        },
        normal_mixed: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_NORMAL_MIXED_DOWN; 0x1B4A7C, 0xDFDFDA, 0xF9FBF8,
                0x1B4A7C],
            mark: Some(Color::rgb(0x6F, 0xC0, 0x72)),
            ..Face::BLANK
        },
        hot_mixed: Face {
            rim: Color::rgb(0x1B, 0x4A, 0x7C),
            down: stops![ramps::CHECK_BOX_HOT_MIXED_DOWN; 0x1B4A7C, 0xFDDB80, 0xFCD87C, 0xE6E6E3,
                0xE6E6E3, 0xF9C249, 0xF9C043, 0x1B4A7C],
            mark: Some(Color::rgb(0x20, 0x9D, 0x26)),
            ..Face::BLANK
        },
    },
    radio: RadioFaces {
        normal: Face {
            rim: Color::rgb(0x16, 0x47, 0x79),
            down: stops![ramps::RADIO_NORMAL_DOWN; 0x1D4C7D, 0x6583A4, 0xDFDFDA, 0xF5F7F4, 0x6D8BAD,
                0x1D4E7D],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x16, 0x47, 0x79),
            down: stops![0.0385: 0x1D4C7E, 0.1154: 0x6E8581, 0.1923: 0xFCD580, 0.2692: 0xF6D495,
                0.3462: 0xF9CF8D, 0.4231: 0xF1C389, 0.5: 0xF1ECD2, 0.5769: 0xF1BF7E,
                0.6538: 0xF8C770, 0.7308: 0xF3CA73, 0.8077: 0xF9C049, 0.8846: 0x6C7764,
                0.9615: 0x1D4E7D],
            mark: Some(Color::rgb(0xF0, 0xF0, 0xDE)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x16, 0x47, 0x79),
            down: stops![ramps::RADIO_PRESSED_DOWN; 0x1D4C7E, 0x5A7893, 0xB5B5AF, 0xD1D0C3,
                0xDEDDCE, 0x6886A1, 0x1D4E7D],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC8, 0xC7, 0xB9),
            down: stops![ramps::RADIO_DISABLED_DOWN; 0xC8C7B9],
            ..Face::BLANK
        },
        normal_checked: Face {
            rim: Color::rgb(0x16, 0x47, 0x79),
            down: stops![ramps::RADIO_NORMAL_CHECKED_DOWN; 0x1D4C7D, 0x6583A4, 0xDFDFDA, 0xF5F7F4,
                0x6D8BAD, 0x1D4E7D],
            mark: Some(Color::rgb(0x46, 0xC2, 0x49)),
            ..Face::BLANK
        },
        hot_checked: Face {
            rim: Color::rgb(0x16, 0x47, 0x79),
            down: stops![0.0385: 0x1D4C7E, 0.1154: 0x6E8581, 0.1923: 0xFCD580, 0.2692: 0xF6D495,
                0.3462: 0xF2E299, 0.4231: 0xF1DC99, 0.5: 0xF1ECD2, 0.5769: 0xF1DA94,
                0.7308: 0xF5C76D, 0.8077: 0xF9C049, 0.8846: 0x6C7764, 0.9615: 0x1D4E7D],
            mark: Some(Color::rgb(0x44, 0xC1, 0x45)),
            ..Face::BLANK
        },
        pressed_checked: Face {
            rim: Color::rgb(0x16, 0x47, 0x79),
            down: stops![ramps::RADIO_PRESSED_CHECKED_DOWN; 0x1D4C7E, 0x5A7893, 0xB5B5AF, 0xD1D0C3,
                0xDEDDCE, 0x6886A1, 0x1D4E7D],
            mark: Some(Color::rgb(0x43, 0xB8, 0x45)),
            ..Face::BLANK
        },
        disabled_checked: Face {
            rim: Color::rgb(0xC8, 0xC7, 0xB9),
            down: stops![ramps::RADIO_DISABLED_CHECKED_DOWN; 0xC8C7B9],
            mark: Some(Color::rgb(0xBE, 0xBE, 0xB4)),
            ..Face::BLANK
        },
    },
    group_box: Face { rim: Color::rgb(0xBD, 0xB6, 0xBD), ..Face::BLANK },
    scroll_arrow_up: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xB3B3BC, 0.0882: 0xFFFFFF, 0.1471: 0xFFFFFF, 0.5588: 0xCACBDA,
                0.8529: 0xC9CADA, 0.9118: 0xD8D8E3, 0.9706: 0x9A9BA9],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0x9192A0, 0.1471: 0xFFFFFF, 0.9118: 0xFFFFFF,
                0.9706: 0x9192A0],
            mark: Some(Color::rgb(0x3D, 0x3B, 0x3B)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0x596363, 0.0882: 0xFFFFFF, 0.3824: 0xFBFAFF, 0.6176: 0xCFCFE3,
                0.8529: 0xCDCEE2, 0.9118: 0xD8D8E3, 0.9706: 0x596363],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0x596363, 0.1471: 0xFFFFFF, 0.9118: 0xFFFFFF,
                0.9706: 0x596363],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0x596363, 0.0882: 0xF5F6FE, 0.1471: 0xBDBFDA, 0.3824: 0xFFFFFF,
                0.8529: 0xFFFFFF, 0.9118: 0x9DB1CC, 0.9706: 0x596363],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0x596363, 0.1471: 0xFFFFFF, 0.2059: 0xCCD1E7,
                0.8529: 0xCCD1E7, 0.9118: 0xFFFFFF, 0.9706: 0x596363],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xED, 0xEE, 0xE4),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0294: 0xFFFFFF, 0.0882: 0xF0EFEA, 0.1471: 0xF6F7F4, 0.8529: 0xE4E4DA,
                0.9118: 0xFFFFFF, 0.9706: 0xCACAB8],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0xEDEDE7, 0.2059: 0xF4F5F0,
                0.7353: 0xEBECE5, 0.8529: 0xE5E5DC, 0.9118: 0xFFFFFF, 0.9706: 0xD6D7C7],
            ..Face::BLANK
        },
    },
    scroll_arrow_left: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xB2B2BC, 0.1471: 0xFFFFFF, 0.2647: 0xFBFDFC,
                0.6176: 0xCACBDA, 0.8529: 0xC9CADA, 0.9118: 0xD8D8E3, 0.9706: 0x9A9BA9],
            across: stops![0.0294: 0x9192A0, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x9192A0],
            mark: Some(Color::rgb(0x3D, 0x3B, 0x3B)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0x596363, 0.1471: 0xFFFFFF, 0.4412: 0xFBFAFF,
                0.6765: 0xCFCFE3, 0.8529: 0xCDCEE2, 0.9118: 0xD8D8E3, 0.9706: 0x596363],
            across: stops![0.0294: 0x596363, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x596363],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0x596363, 0.1471: 0xF5F6FE, 0.2059: 0xBDBFDA,
                0.4412: 0xFEFDFD, 0.8529: 0xFFFFFF, 0.9118: 0x9DB1CC, 0.9706: 0x596363],
            across: stops![0.0294: 0x596363, 0.0882: 0xFFFFFF, 0.1471: 0xBDBFDA, 0.8529: 0xBDBFDA,
                0.9118: 0xFFFFFF, 0.9706: 0x596363],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xED, 0xEE, 0xE4),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0xEDEDE7, 0.2059: 0xF4F5F0,
                0.7353: 0xEBECE5, 0.8529: 0xE5E5DC, 0.9118: 0xFFFFFF, 0.9706: 0xD6D7C7],
            across: stops![0.0294: 0xFFFFFF, 0.0882: 0xF0EFEA, 0.1471: 0xF6F7F4, 0.8529: 0xE4E4DA,
                0.9118: 0xFFFFFF, 0.9706: 0xCACAB8],
            ..Face::BLANK
        },
    },
    scroll_thumb_v: LitGreyedFaces {
        normal: Face {
            down: stops![0.0227: 0xB5B5BD, 0.0682: 0xFFFFFF, 0.1136: 0xE8E6ED, 0.8864: 0xE7E7EE,
                0.9318: 0xCECFDE, 0.9773: 0x9A9BAA],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0x9192A0, 0.1471: 0xFFFFFF, 0.2647: 0xECEBF0,
                0.4412: 0xE8E6ED, 0.7941: 0xCACBDA, 0.8529: 0xCBCCDB, 0.9118: 0xFFFFFF,
                0.9706: 0x9192A0],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0227: 0x596363, 0.0682: 0xFFFFFF, 0.1136: 0xECEBF3, 0.8864: 0xEDECF4,
                0.9318: 0xD1D2E2, 0.9773: 0x596363],
            across: stops![0.0294: 0xE8EDF8, 0.0882: 0x596363, 0.1471: 0xFFFFFF, 0.4412: 0xEBECF3,
                0.7941: 0xC7C8DB, 0.8529: 0xC9C9DC, 0.9118: 0xFFFFFF, 0.9706: 0x596363],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0227: 0x596363, 0.0682: 0xFFFFFF, 0.1136: 0xECEBF3, 0.8864: 0xEDECF4,
                0.9318: 0xD1D2E2, 0.9773: 0x596363],
            across: stops![0.0294: 0xE8EDF8, 0.0882: 0x596363, 0.1471: 0xFFFFFF, 0.4412: 0xEBECF3,
                0.7941: 0xC7C8DB, 0.8529: 0xC9C9DC, 0.9118: 0xFFFFFF, 0.9706: 0x596363],
            ..Face::BLANK
        },
        disabled: Face {
            down: stops![0.0227: 0xB5B5BD, 0.0682: 0xFFFFFF, 0.1136: 0xE8E6ED, 0.8864: 0xE7E7EE,
                0.9318: 0xCECFDE, 0.9773: 0x9A9BAA],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0x9192A0, 0.1471: 0xFFFFFF, 0.2647: 0xECEBF0,
                0.4412: 0xE8E6ED, 0.7941: 0xCACBDA, 0.8529: 0xCBCCDB, 0.9118: 0xFFFFFF,
                0.9706: 0x9192A0],
            ..Face::BLANK
        },
    },
    scroll_thumb_h: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xEAEAE7, 0.0882: 0xB5B5BD, 0.1471: 0xFFFFFF, 0.2647: 0xECEBF0,
                0.4412: 0xE8E6ED, 0.7353: 0xCCCDDC, 0.8529: 0xCBCCDB, 0.9118: 0xC6C5D5,
                0.9706: 0x9A9BA9],
            across: stops![0.0227: 0x9192A0, 0.0682: 0xFFFFFF, 0.1136: 0xE8E6ED, 0.1591: 0xE7E8EF,
                0.8864: 0xE7E7EE, 0.9318: 0xFFFFFF, 0.9773: 0x9192A0],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xEAEAE7, 0.0882: 0x596363, 0.1471: 0xFFFFFF, 0.4412: 0xEDECF4,
                0.7353: 0xCACADC, 0.9118: 0xC1C2D5, 0.9706: 0x596363],
            across: stops![0.0227: 0x596363, 0.0682: 0xFFFFFF, 0.1136: 0xEDECF4, 0.1591: 0xEBECF3,
                0.8864: 0xECEBF3, 0.9318: 0xFFFFFF, 0.9773: 0x596363],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xEAEAE7, 0.0882: 0x596363, 0.1471: 0xFFFFFF, 0.4412: 0xEDECF4,
                0.7353: 0xCACADC, 0.9118: 0xC1C2D5, 0.9706: 0x596363],
            across: stops![0.0227: 0x596363, 0.0682: 0xFFFFFF, 0.1136: 0xEDECF4, 0.1591: 0xEBECF3,
                0.8864: 0xECEBF3, 0.9318: 0xFFFFFF, 0.9773: 0x596363],
            ..Face::BLANK
        },
        disabled: Face {
            down: stops![0.0294: 0xEAEAE7, 0.0882: 0xB5B5BD, 0.1471: 0xFFFFFF, 0.2647: 0xECEBF0,
                0.4412: 0xE8E6ED, 0.7353: 0xCCCDDC, 0.8529: 0xCBCCDB, 0.9118: 0xC6C5D5,
                0.9706: 0x9A9BA9],
            across: stops![0.0227: 0x9192A0, 0.0682: 0xFFFFFF, 0.1136: 0xE8E6ED, 0.1591: 0xE7E8EF,
                0.8864: 0xE7E7EE, 0.9318: 0xFFFFFF, 0.9773: 0x9192A0],
            ..Face::BLANK
        },
    },
    scroll_grip_v: ScrollGripFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0625: 0xFFFFFF, 0.1875: 0x8B91A0],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0625: 0xFFFFFF, 0.1875: 0x8B91A0],
            ..Face::BLANK
        },
        disabled: Some(Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0625: 0xFFFFFF, 0.1875: 0x8B91A0],
            ..Face::BLANK
        }),
    },
    scroll_track_v: ScrollTrackFaces {
        normal: Face {
            across: stops![0.0294: 0xE4E4ED, 0.0882: 0xEBEEF3, 0.7941: 0xFBFDFE, 0.9118: 0xFBFDFE,
                0.9706: 0xE4E4ED],
            ..Face::BLANK
        },
        pressed: Face {
            across: stops![0.0294: 0xC0C0D6, 0.0882: 0xD1D5E2, 0.7941: 0xF7F6FD, 0.9118: 0xF7F6FD,
                0.9706: 0xC0C0D6],
            ..Face::BLANK
        },
        disabled: Face {
            across: stops![0.0294: 0xE4E4ED, 0.0882: 0xEBEEF3, 0.7941: 0xFBFDFE, 0.9118: 0xFBFDFE,
                0.9706: 0xE4E4ED],
            ..Face::BLANK
        },
    },
    scroll_track_h: ScrollTrackFaces {
        normal: Face {
            rim: Color::rgb(0xFB, 0xFD, 0xFE),
            inner: Color::rgb(0xFB, 0xFD, 0xFE),
            halo: None,
            down: stops![0.0294: 0xE4E4ED, 0.0882: 0xEBEEF3, 0.7941: 0xFBFDFE, 0.9118: 0xFBFDFE,
                0.9706: 0xE4E4ED],
            across: stops![ramps::SCROLL_TRACK_H_NORMAL_ACROSS; 0xF8F9FB],
            mark: None,
        },
        pressed: Face {
            rim: Color::rgb(0xF7, 0xF6, 0xFD),
            inner: Color::rgb(0xF7, 0xF6, 0xFD),
            halo: None,
            down: stops![0.0294: 0xC0C0D6, 0.0882: 0xD1D5E2, 0.7941: 0xF7F6FD, 0.9118: 0xF7F6FD,
                0.9706: 0xC0C0D6],
            across: stops![ramps::SCROLL_TRACK_H_PRESSED_ACROSS; 0xF1F0F6],
            mark: None,
        },
        disabled: Face {
            rim: Color::rgb(0xFB, 0xFD, 0xFE),
            inner: Color::rgb(0xFB, 0xFD, 0xFE),
            halo: None,
            down: stops![0.0294: 0xE4E4ED, 0.0882: 0xEBEEF3, 0.7941: 0xFBFDFE, 0.9118: 0xFBFDFE,
                0.9706: 0xE4E4ED],
            across: stops![ramps::SCROLL_TRACK_H_DISABLED_ACROSS; 0xF8F9FB],
            mark: None,
        },
    },
    edit_border: GreyedFaces {
        normal: Face { rim: Color::rgb(0xA3, 0xA9, 0xB0), ..Face::BLANK },
        disabled: Face {
            rim: Color::rgb(0xC7, 0xC6, 0xB8),
            inner: Color::rgb(0xF5, 0xF4, 0xE9),
            ..Face::BLANK
        },
    },
    list_border: Some(GreyedFaces {
        normal: Face { rim: Color::rgb(0x7C, 0x98, 0xB7), ..Face::BLANK },
        disabled: Face {
            rim: Color::rgb(0xC7, 0xC6, 0xB8),
            inner: Color::rgb(0xF5, 0xF4, 0xE9),
            ..Face::BLANK
        },
    }),
    combo_drop: LitGreyedFaces {
        normal: Face {
            down: stops![0.0263: 0xB2B2BC, 0.0789: 0xFFFFFF, 0.1316: 0xFFFFFF, 0.2895: 0xF4F6F7,
                0.4474: 0xD8D8E3, 0.6053: 0xCACBDA, 0.8684: 0xC9CADA, 0.9211: 0xD8D8E3,
                0.9737: 0x9A9BA9],
            across: stops![0.0294: 0x9192A0, 0.0882: 0xFFFFFF, 0.1471: 0xF4F6F7, 0.8529: 0xF4F6F7,
                0.9118: 0xFFFFFF, 0.9706: 0x9192A0],
            mark: Some(Color::rgb(0x3D, 0x3B, 0x3B)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0263: 0x596363, 0.0789: 0xFFFFFF, 0.3947: 0xFBFAFF, 0.6579: 0xCFCFE3,
                0.8684: 0xCDCEE2, 0.9211: 0xD8D8E3, 0.9737: 0x596363],
            across: stops![0.0294: 0x596363, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x596363],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0263: 0x414646, 0.0789: 0xF5F6FE, 0.1316: 0xBDBFDA, 0.2368: 0xDADCEB,
                0.2895: 0xDADCEB, 0.3947: 0xFEFDFD, 0.4474: 0xFFFFFF, 0.8684: 0xFFFFFF,
                0.9211: 0x9DB1CC, 0.9737: 0x414646],
            across: stops![0.0294: 0x414646, 0.0882: 0xFFFFFF, 0.1471: 0xDDE1EF, 0.2059: 0xDADCEB,
                0.8529: 0xDDE1EF, 0.9118: 0xFFFFFF, 0.9706: 0x414646],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            inner: Color::rgb(0xE5, 0xE5, 0xDC),
            down: stops![0.0263: 0xFFFFFF, 0.0789: 0xEDEDE7, 0.1316: 0xF4F5F0, 0.8158: 0xEBECE5,
                0.9211: 0xE5E5DC, 0.9737: 0xFFFFFF],
            across: stops![0.0294: 0xFFFFFF, 0.0882: 0xEBECE4, 0.1471: 0xF2F4ED, 0.9118: 0xE6E7DD,
                0.9706: 0xFFFFFF],
            ..Face::BLANK
        },
    },
    tab_item: TabItemFaces {
        normal: Face {
            rim: Color::rgb(0x8E, 0xA3, 0xB2),
            down: stops![0.0833: 0xFFFFFF, 0.3056: 0xFFFFFF, 0.4722: 0xF1F0FD, 0.5278: 0xEAE9F9,
                0.5833: 0xEAE9F8, 0.6944: 0xDFDEF0, 0.75: 0xDADBEC, 0.9167: 0xC4C5DC,
                0.9722: 0xBDBCD7],
            across: stops![0.0: 0xFFFFFF],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x96, 0x9D, 0xA1),
            down: stops![0.0833: 0xFFD137, 0.1666: 0xFFD037, 0.1667: 0xFFFFFF, 0.3056: 0xFFFFFF,
                0.4722: 0xF1F0FD, 0.5278: 0xEAE9F9, 0.5833: 0xEAE9F8, 0.8056: 0xD4D5E8,
                0.9722: 0xBDBCD7],
            across: stops![0.0: 0xFFFFFF],
            mark: Some(Color::rgb(0xE5, 0x92, 0x27)),
            ..Face::BLANK
        },
        checked: Face {
            rim: Color::rgb(0x8E, 0x98, 0x9A),
            down: stops![ramps::TAB_ITEM_CHECKED_DOWN; 0xFFD137, 0xFFD037, 0xFCFEFE, 0xFCFEFE],
            across: stops![ramps::TAB_ITEM_CHECKED_ACROSS; 0xFFFFFF],
            mark: Some(Color::rgb(0xE5, 0x92, 0x27)),
            ..Face::BLANK
        },
    },
    tab_pane: RestFaces {
        normal: Face {
            rim: Color::rgb(0x8E, 0x98, 0x9A),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0: 0xFCFEFE, 1.0: 0xF6F4F0],
            across: stops![ramps::TAB_PANE_NORMAL_ACROSS; 0xCFCDBD, 0xE2E3DE],
            ..Face::BLANK
        },
    },
    progress_bar: Face {
        down: stops![ramps::PROGRESS_BAR_NORMAL_DOWN; 0x666667, 0xBCBCBD, 0xEEEDEE, 0xFFFFFF,
            0xFFFFFF, 0xEEEDEE, 0x666667],
        ..Face::BLANK
    },
    progress_chunk: Face {
        down: stops![0.0714: 0x90B18B, 0.2143: 0x9ED395, 0.3571: 0x9ED395, 0.5: 0x70A467,
            0.9286: 0x92C789],
        ..Face::BLANK
    },
    trackbar_track: Face {
        down: stops![ramps::TRACKBAR_TRACK_NORMAL_DOWN; 0x9B9A97, 0xF3F1E8, 0xEFEFDF, 0xFFFFFF],
        ..Face::BLANK
    },
    trackbar_thumb: LitGreyedFaces {
        normal: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0238: 0xB3C1CB, 0.0714: 0x61CD66, 0.1667: 0x1EB424],
            across: stops![0.0455: 0xB3C1CB, 0.1364: 0xD3D1E0, 0.2273: 0xFFFFFF, 0.3182: 0xF0F1F0,
                0.4091: 0xD3D3DF, 0.5909: 0xD3D3DF, 0.6818: 0xC5C4D1, 0.7727: 0xC5C4D1,
                0.8636: 0xB6B4C2, 0.9545: 0x748490],
            mark: Some(Color::rgb(0x17, 0x8D, 0x1B)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0238: 0xB3C1CB, 0.0714: 0xFBD070, 0.1667: 0xF9BC30],
            across: stops![0.0455: 0xB3C1CB, 0.1364: 0xD3D1E0, 0.2273: 0xFFFFFF, 0.3182: 0xF0F1F0,
                0.4091: 0xD3D3DF, 0.5909: 0xD3D3DF, 0.6818: 0xC5C4D1, 0.7727: 0xC5C4D1,
                0.8636: 0xB6B4C2, 0.9545: 0x748490],
            mark: Some(Color::rgb(0xC0, 0x93, 0x29)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0238: 0xB3C1CB, 0.0714: 0x5EB458, 0.1667: 0x1B9112],
            across: stops![0.0455: 0xB3C1CB, 0.1364: 0xD3D1E0, 0.2273: 0xFFFFFF, 0.3182: 0xF0F1F0,
                0.4091: 0xD3D3DF, 0.5909: 0xD3D3DF, 0.6818: 0xC5C4D1, 0.7727: 0xC5C4D1,
                0.8636: 0xB6B4C2, 0.9545: 0x748490],
            mark: Some(Color::rgb(0x15, 0x72, 0x0E)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xD5, 0xD3, 0xC4),
            down: stops![0.0238: 0xD5D3C4, 0.119: 0xCCCBBE, 0.1667: 0xF5F4E9],
            across: stops![ramps::TRACKBAR_THUMB_DISABLED_ACROSS; 0xD5D3C4, 0xF7F7ED, 0xF5F4E9,
                0xE2E2D8, 0xBDBBAB],
            ..Face::BLANK
        },
    },
    trackbar_track_v: Face {
        across: stops![ramps::TRACKBAR_TRACK_V_NORMAL_ACROSS; 0x969591, 0xEAEBE3, 0xF3F2E9,
            0xFFFEFE],
        ..Face::BLANK
    },
    trackbar_thumb_v: LitFaces {
        normal: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0455: 0xB3C1CB, 0.1364: 0xD3D1E0, 0.2273: 0xFFFFFF, 0.5: 0xD3D1E0,
                0.5909: 0xD3D3DF, 0.6818: 0xC5C4D1, 0.7727: 0xC5C4D1, 0.8636: 0xB6B4C2,
                0.9545: 0x748490],
            across: stops![ramps::TRACKBAR_THUMB_V_NORMAL_ACROSS; 0xB3C1CB, 0x62D268, 0x42CA47,
                0xD3D1DF, 0xD3D1DF, 0x1CAA21, 0x19961E, 0x748490],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0455: 0xB3C1CB, 0.1364: 0xD3D1E0, 0.2273: 0xFFFFFF, 0.5: 0xD3D1E0,
                0.5909: 0xD3D3DF, 0.6818: 0xC5C4D1, 0.7727: 0xC5C4D1, 0.8636: 0xB6B4C2,
                0.9545: 0x748490],
            across: stops![ramps::TRACKBAR_THUMB_V_HOT_ACROSS; 0xB3C1CB, 0xFBD070, 0xFAC854,
                0xD3D1DF, 0xD3D1DF, 0xE1AA2C, 0xC4962A, 0x748490],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0455: 0xB3C1CB, 0.1364: 0xD3D1E0, 0.2273: 0xFFFFFF, 0.5: 0xD3D1E0,
                0.5909: 0xD3D3DF, 0.6818: 0xC5C4D1, 0.7727: 0xC5C4D1, 0.8636: 0xB6B4C2,
                0.9545: 0x748490],
            across: stops![ramps::TRACKBAR_THUMB_V_PRESSED_ACROSS; 0xB3C1CB, 0x5EB458, 0x41A33A,
                0xD3D1DF, 0xD3D1DF, 0x188310, 0x16760F, 0x748490],
            ..Face::BLANK
        },
    },
    spin_up: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0xB2B2BC, 0.1875: 0xFFFFFF, 0.3125: 0xFFFFFF, 0.5625: 0xC9CADA,
                0.6875: 0xC9CADA, 0.8125: 0xD8D8E3, 0.9375: 0x9A9BA9],
            across: stops![0.0333: 0x9192A0, 0.1: 0xD5D5DA, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xD5D5DA, 0.9667: 0x9192A0],
            mark: Some(Color::rgb(0x3D, 0x3B, 0x3B)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0x596363, 0.1875: 0xFFFFFF, 0.3125: 0xFFFFFF, 0.4375: 0xEFEEF9,
                0.5625: 0xCDCEE2, 0.8125: 0xD8D8E3, 0.9375: 0x596363],
            across: stops![0.0333: 0x596363, 0.1: 0xD5D5DA, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xD5D5DA, 0.9667: 0x596363],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x596363, 0.1875: 0xF5F6FE, 0.3125: 0xBDBFDA, 0.4375: 0xFEFDFD,
                0.5625: 0xFFFFFF, 0.6875: 0xFFFFFF, 0.8125: 0x9DB1CC, 0.9375: 0x596363],
            across: stops![0.0333: 0x596363, 0.1: 0xD5DAD8, 0.1667: 0xF5F6FE, 0.8333: 0xF5F6FE,
                0.9: 0xD5DAD8, 0.9667: 0x596363],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xE6, 0xE7, 0xDD),
            inner: Color::rgb(0xEA, 0xEB, 0xE2),
            down: stops![0.0625: 0xEBECE4, 0.1875: 0xF2F4ED, 0.9375: 0xEFEFEB],
            across: stops![0.0333: 0xF0EFEA, 0.1: 0xF6F7F4, 0.7667: 0xEEEFE8, 0.9667: 0xE5E5DC],
            ..Face::BLANK
        },
    },
    spin_down: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0xB2B2BC, 0.1875: 0xFFFFFF, 0.3125: 0xFFFFFF, 0.5625: 0xF4F6F7,
                0.6875: 0xC9CADA, 0.8125: 0xD8D8E3, 0.9375: 0x9A9BA9],
            across: stops![0.0333: 0x9192A0, 0.1: 0xD5D5DA, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xD5D5DA, 0.9667: 0x9192A0],
            mark: Some(Color::rgb(0x3D, 0x3B, 0x3B)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0x596363, 0.1875: 0xFFFFFF, 0.5625: 0xFFFFFF, 0.6875: 0xCDCEE2,
                0.8125: 0xD8D8E3, 0.9375: 0x596363],
            across: stops![0.0333: 0x596363, 0.1: 0xD5D5DA, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xD5D5DA, 0.9667: 0x596363],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x596363, 0.1875: 0xF5F6FE, 0.3125: 0xBDBFDA, 0.5625: 0xDADCEB,
                0.6875: 0xFFFFFF, 0.8125: 0x9DB1CC, 0.9375: 0x596363],
            across: stops![0.0333: 0x596363, 0.1: 0xD5DAD8, 0.1667: 0xF5F6FE, 0.8333: 0xF5F6FE,
                0.9: 0xD5DAD8, 0.9667: 0x596363],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xE5, 0xE5, 0xDC),
            inner: Color::rgb(0xEA, 0xEB, 0xE2),
            down: stops![0.0625: 0xF0EFEA, 0.5625: 0xEEEFE8, 0.9375: 0xE5E5DC],
            across: stops![0.0333: 0xE6E7DD, 0.1: 0xEFEFEB, 0.5: 0xEAEBE2, 0.7: 0xEFEFEB,
                0.9667: 0xE5E5DC],
            ..Face::BLANK
        },
    },
    help_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x69, 0x71, 0x8C),
            down: stops![0.0238: 0x69718C, 0.0714: 0xFFFFFF, 0.2143: 0xDFDEE9, 0.5476: 0xC6C7D8,
                0.8333: 0xA5A5C0, 0.881: 0x999ABC, 0.9286: 0x8284AE, 0.9762: 0x69718C],
            across: stops![0.0238: 0x69718C, 0.0714: 0xC6C6DA, 0.4048: 0xC3C4D7, 0.4524: 0x999ABC,
                0.5: 0x9E9FBE, 0.5476: 0xB4B3CA, 0.6905: 0xC6C7D8, 0.9286: 0xC6C6DA,
                0.9762: 0x69718C],
            mark: Some(Color::rgb(0x25, 0x24, 0x34)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x5D, 0x66, 0x82),
            down: stops![0.0238: 0x5D6682, 0.0714: 0xFFFFFF, 0.1667: 0xFFFFFF, 0.4048: 0xEAE9F8,
                0.5952: 0xD4D5E8, 0.8333: 0xAEAECC, 0.881: 0x9FA0C4, 0.9286: 0x8183AF,
                0.9762: 0x5D6682],
            across: stops![0.0238: 0x5D6682, 0.0714: 0xDBDBEF, 0.3571: 0xD4D5E8, 0.4048: 0xDCDCEE,
                0.4524: 0x9FA0C4, 0.5: 0xA7A7C7, 0.5476: 0xC4C5DC, 0.6905: 0xDADBEC,
                0.9286: 0xDBDBEF, 0.9762: 0x5D6682],
            mark: Some(Color::rgb(0x25, 0x24, 0x34)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x4D, 0x55, 0x6C),
            down: stops![0.0238: 0x4D556C, 0.0714: 0xECE8F8, 0.119: 0x8A8CAC, 0.1667: 0x999AB3,
                0.4524: 0xBDBED1, 0.6429: 0xC5C4DA, 0.7857: 0xD8D6E8, 0.881: 0xFEFCFF,
                0.9286: 0xFFFFFF, 0.9762: 0x4D556C],
            across: stops![0.0238: 0x4D556C, 0.0714: 0xBBBBD2, 0.4048: 0xC5C4D8, 0.4524: 0x999AB3,
                0.5: 0xA4A4BC, 0.5476: 0xCCCBE0, 0.6905: 0xBEBED3, 0.9286: 0xBBBBD2,
                0.9762: 0x4D556C],
            mark: Some(Color::rgb(0x25, 0x24, 0x34)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xA7, 0xAA, 0xB7),
            down: stops![0.0238: 0xA7AAB7, 0.0714: 0xFFFFFF, 0.119: 0xF3F2F7, 0.2143: 0xE8E7EE,
                0.5476: 0xDBDDE4, 0.7857: 0xCDCCD9, 0.9286: 0xBBBBD1, 0.9762: 0xA7AAB7],
            across: stops![0.0238: 0xA7AAB7, 0.0714: 0xD9D9E3, 0.119: 0xDBDDE4, 0.4048: 0xDBDAE3,
                0.4524: 0xC1C2D3, 0.6905: 0xDBDDE4, 0.9286: 0xD9D9E3, 0.9762: 0xA7AAB7],
            mark: Some(Color::rgb(0x92, 0x91, 0x9A)),
            ..Face::BLANK
        },
    },
    size_box: RestFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            inner: Color::rgb(0xB6, 0xB4, 0x9E),
            down: stops![ramps::SIZE_BOX_NORMAL_DOWN; 0xB6B39F, 0xB6B4A0, 0xFFFFFF, 0xB6B39F,
                0xB6B4A0, 0xFFFFFF, 0xB6B39F, 0xB6B4A0, 0xFFFFFF],
            ..Face::BLANK
        },
    },
    toolbar_button: ToolbarFaces {
        hot: Face {
            rim: Color::rgb(0xCC, 0xCC, 0xC1),
            down: stops![0.0132: 0xCCCCC1, 0.0395: 0xFEFFFD, 0.2237: 0xF5F7F0, 0.8816: 0xF0F2E9,
                0.9079: 0xEDEEE4, 0.9605: 0xD6D1C5, 0.9868: 0xCCCCC1],
            across: stops![0.0556: 0xCCCCC1, 0.1667: 0xF4F5EE, 0.6111: 0xF2F3EC, 0.8333: 0xE8E6DD,
                0.9444: 0xCCCCC1],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x9A, 0x9B, 0x8F),
            down: stops![ramps::TOOLBAR_BUTTON_PRESSED_DOWN; 0x9A9B8F, 0xDBD9CF, 0xE7E5DF, 0xDFDED7,
                0xEAEAE5, 0x9A9B8F],
            across: stops![0.0556: 0x9A9B8F, 0.1667: 0xDDDBD4, 0.8333: 0xE4E2DB, 0.9444: 0x9A9B8F],
            ..Face::BLANK
        },
        checked: Face {
            rim: Color::rgb(0x7F, 0x92, 0xA4),
            down: stops![ramps::TOOLBAR_BUTTON_CHECKED_DOWN; 0x7F92A4, 0xFFFFFF, 0xFFFFFF,
                0x7F92A4],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_ACROSS; 0x7F92A4, 0xFFFFFF, 0xFFFFFF,
                0x7F92A4],
            ..Face::BLANK
        },
        checked_hot: Face {
            rim: Color::rgb(0x7F, 0x92, 0xA4),
            down: stops![0.0132: 0x7F92A4, 0.0395: 0xFFFFFF, 0.9079: 0xFCFAF9, 0.9605: 0xE3DDD7,
                0.9868: 0x7F92A4],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_HOT_ACROSS; 0x7F92A4, 0xFFFEFE, 0xFEFDFD,
                0xF2F0EC, 0x7F92A4],
            ..Face::BLANK
        },
    },
    toolbar_separator: RestFaces {
        normal: Face { rim: Color::rgb(0xBD, 0xBD, 0xC3), ..Face::BLANK },
    },
    rebar: RestFaces {
        normal: Face {
            rim: Color::rgb(0xF2, 0xF4, 0xED),
            inner: Color::rgb(0xF2, 0xF4, 0xED),
            down: stops![0.0385: 0xE9EAEB],
            across: stops![0.0016: 0xF3F5ED, 0.9984: 0xE0E0EA],
            ..Face::BLANK
        },
    },
    rebar_band: RestFaces {
        normal: Face {
            down: stops![ramps::REBAR_BAND_NORMAL_DOWN; 0xD7D2BB, 0xFFFFFF],
            ..Face::BLANK
        },
    },
    header_item: LitFaces {
        normal: Face {
            down: stops![0.025: 0xF9FCFD, 0.825: 0xF9FCFD, 0.975: 0xBBBBCC],
            across: stops![0.0278: 0xF9FCFD, 0.8611: 0xF9FCFD, 0.9167: 0xB3B3C6, 0.9722: 0xFFFEFE],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.025: 0xFFFEFE, 0.825: 0xFFFEFE, 0.875: 0xF3B200, 0.925: 0xF9CA49,
                0.975: 0xF8BC17],
            across: stops![0.0278: 0xFFFEFE],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x7E, 0x7D, 0x97),
            down: stops![0.025: 0xB8B7C6, 0.125: 0xF1F0F5, 0.925: 0xF1F0F5, 0.975: 0x7E7D97],
            ..Face::BLANK
        },
    },
    header_filler: RestFaces {
        normal: Face {
            down: stops![0.025: 0xE0E3E4, 0.825: 0xE0E3E4, 0.975: 0xBDC1C1],
            ..Face::BLANK
        },
    },
    status_bar: RestFaces {
        normal: Face {
            down: stops![0.0217: 0x87888D, 0.0652: 0xB3B4B9, 0.1087: 0xC9CACE, 0.1522: 0xDADAE0,
                0.1957: 0xDFE0E6, 0.7609: 0xDADAE1, 0.9348: 0xC6C7CE, 0.9783: 0xCFD0D7],
            across: stops![0.0074: 0xE9EAEB, 0.9926: 0xDBDAE2],
            ..Face::BLANK
        },
    },
    status_pane: RestFaces {
        normal: Face { across: stops![0.5: 0xC5C4B0, 0.8333: 0xFFFFFF], ..Face::BLANK },
    },
    task_pane: RestFaces {
        normal: Face {
            inner: Color::rgb(0xC1, 0xC4, 0xD3),
            down: stops![ramps::TASK_PANE_NORMAL_DOWN; 0xC2C5D4, 0xAFB0C6],
            ..Face::BLANK
        },
    },
    task_group_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFE, 0xFE),
            down: stops![0.1667: 0xEEEDF2],
            across: stops![0.0027: 0xFFFFFF, 0.9973: 0xD5D5DF],
            ..Face::BLANK
        },
    },
    task_group_body: RestFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            across: stops![ramps::TASK_GROUP_BODY_NORMAL_ACROSS; 0xFFFFFF, 0xF0F0F5, 0xFFFFFF],
            ..Face::BLANK
        },
    },
    task_collapse: Face {
        rim: Color::rgb(0xC0, 0xC1, 0xD3),
        inner: Color::rgb(0xE9, 0xEA, 0xF0),
        halo: Some((Color::rgb(0x6E, 0x70, 0x8E), 64)),
        mark: Some(Color::rgb(0x2E, 0x43, 0x77)),
        ..Face::BLANK
    },
    task_collapse_hot: Face {
        rim: Color::rgb(0xC0, 0xC1, 0xD3),
        inner: Color::rgb(0xE9, 0xEA, 0xF0),
        halo: Some((Color::rgb(0x6E, 0x70, 0x8E), 64)),
        mark: Some(Color::rgb(0x7B, 0x7A, 0x79)),
        ..Face::BLANK
    },
    explorer_bar_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0x9B, 0x9B, 0x9F),
            across: stops![ramps::EXPLORER_BAR_HEADER_NORMAL_ACROSS; 0xF3F5ED, 0xE0E0EA],
            ..Face::BLANK
        },
    },
    explorer_bar_close_hot: Face {
        rim: Color::rgb(0xCC, 0xCC, 0xC1),
        down: stops![0.0294: 0xCCCCC1, 0.0882: 0xFEFFFD, 0.3235: 0xF5F7F0, 0.7353: 0xF0F2E9,
            0.7941: 0xEDEEE4, 0.9118: 0xD6D1C5, 0.9706: 0xCCCCC1],
        across: stops![0.025: 0xCCCCC1, 0.075: 0xF3F4EC, 0.125: 0xF3F5ED, 0.825: 0xF1F3EB,
            0.925: 0xE7E5DB, 0.975: 0xCCCCC1],
        mark: Some(Color::rgb(0x00, 0x00, 0x00)),
        ..Face::BLANK
    },
    explorer_bar_close_pressed: Face {
        rim: Color::rgb(0x9A, 0x9B, 0x8F),
        down: stops![0.0294: 0x9A9B8F, 0.0882: 0xDBD9CF, 0.2059: 0xE7E5DF, 0.7353: 0xDFDED7,
            0.9118: 0xEAEAE5, 0.9706: 0x9A9B8F],
        across: stops![0.025: 0x9A9B8F, 0.075: 0xDDDCD2, 0.225: 0xE1DFD9, 0.925: 0xE4E2DB,
            0.975: 0x9A9B8F],
        ..Face::BLANK
    },
    places_bar: RestFaces {
        normal: Face {
            rim: Color::rgb(0xE5, 0xE4, 0xD1),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![ramps::PLACES_BAR_NORMAL_DOWN; 0xE5E4D1, 0xFFFFFF, 0xF9F9F3, 0xF9F9F3,
                0xFFFFFF, 0xC8C6B7],
            ..Face::BLANK
        },
    },
    tray_arrow: ArrowRecipe {
        radius: 9.5,
        rim_width: 1.0,
        rim: [Color::rgb(0x2A, 0x2A, 0x2C), Color::rgb(0xF6, 0xF6, 0xFA)],
        rim_axis: DIAGONAL,
        shading: Shading::Lit,
        chevron: OUTLINED,
        states: [
            lit(
                [
                    Color::rgb(0xF6, 0xF8, 0xF8),
                    Color::rgb(0x98, 0x98, 0xA4),
                    Color::rgb(0x84, 0x86, 0xA6),
                ],
                Color::rgb(0xFF, 0xFF, 0xFF),
                Color::rgb(0x7A, 0x7C, 0x96),
            ),
            lit(
                [
                    Color::rgb(0xFF, 0xFF, 0xFF),
                    Color::rgb(0xBB, 0xBC, 0xC8),
                    Color::rgb(0xA4, 0xA6, 0xCA),
                ],
                Color::rgb(0xFF, 0xFF, 0xFF),
                Color::rgb(0x7A, 0x7C, 0x96),
            ),
            lit(
                [
                    Color::rgb(0xDF, 0xE0, 0xE0),
                    Color::rgb(0x86, 0x86, 0x94),
                    Color::rgb(0x6D, 0x6F, 0x91),
                ],
                Color::rgb(0xF8, 0xFA, 0xFA),
                Color::rgb(0x5A, 0x66, 0x70),
            ),
        ],
    },
    start_menu: StartMenu {
        band: stops![0.0: 0xFBFBFD, 0.08: 0xE7E7EF, 0.5: 0xC9C9D6, 0.92: 0xB4B4C6, 1.0: 0x9393A8],
        edge: Color::rgb(0xA9, 0xA9, 0xBC),
        accent: Color::rgb(0xE8, 0x9E, 0x46),
        band_ink: Color::rgb(0x1F, 0x1F, 0x33),
        band_shadow: Color::rgb(0xFF, 0xFF, 0xFF),
        places: Color::rgb(0xF0, 0xF0, 0xF5),
        places_edge: Color::rgb(0xC9, 0xC9, 0xD6),
        places_ink: Color::rgb(0x1F, 0x1F, 0x33),
        rule: Color::rgb(0xD9, 0xD9, 0xE0),
    },
    welcome_band: Color::rgb(0x45, 0x45, 0x5A),
    welcome_field: Color::rgb(0x63, 0x63, 0x7D),
    welcome_glow: Color::rgb(0x72, 0x72, 0x96),
    welcome_rule: Color::rgb(0xF0, 0xF0, 0xF8),
    welcome_text: Color::rgb(0xFF, 0xFF, 0xFF),
    welcome_tile_hot: Color::rgb(0x72, 0x72, 0x94),
    welcome_tile_frame: Color::rgb(0xFF, 0xFF, 0xFF),
};
