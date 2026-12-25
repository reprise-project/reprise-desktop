use super::*;
use crate::theme::Color;

pub const STEEL: Scheme = Scheme {
    name: "steel",
    system: System {
        active_title: Color::rgb(0x60, 0x74, 0x89),
        gradient_active_title: Color::rgb(0x77, 0x88, 0x9B),
        inactive_title: Color::rgb(0xAE, 0xB9, 0xC4),
        gradient_inactive_title: Color::rgb(0xBB, 0xC5, 0xD1),
        title_text: Color::rgb(0xFF, 0xFF, 0xFF),
        inactive_title_text: Color::rgb(0x41, 0x4F, 0x5D),
        button_face: Color::rgb(0xDF, 0xDE, 0xE3),
        button_hilight: Color::rgb(0xFF, 0xFF, 0xFF),
        button_light: Color::rgb(0xF0, 0xF0, 0xE1),
        button_shadow: Color::rgb(0x9B, 0x9B, 0x9F),
        button_dk_shadow: Color::rgb(0x6E, 0x6D, 0x62),
        button_text: Color::rgb(0x00, 0x00, 0x00),
        background: Color::rgb(0x41, 0x4F, 0x5D),
        window: Color::rgb(0xFF, 0xFF, 0xFF),
        window_frame: Color::rgb(0x00, 0x00, 0x00),
        window_text: Color::rgb(0x00, 0x00, 0x00),
        hilight: Color::rgb(0x4E, 0x6C, 0x8B),
        hilight_text: Color::rgb(0xFF, 0xFF, 0xFF),
        gray_text: Color::rgb(0xAA, 0xA7, 0x96),
        menu: Color::rgb(0xFF, 0xFF, 0xFF),
        menu_text: Color::rgb(0x00, 0x00, 0x00),
        desktop_text: Color::rgb(0xFF, 0xFF, 0xFF),
        info_bk: Color::rgb(0xFD, 0xFF, 0xE0),
        info_text: Color::rgb(0x00, 0x00, 0x00),
        menu_hilight: Color::rgb(0x4E, 0x6C, 0x8B),
        menu_bar: Color::rgb(0xE0, 0xE0, 0xEA),
        hot_light: Color::rgb(0x22, 0x4A, 0x71),
        menu_band: Color::rgb(0x3E, 0x4C, 0x5A),
        gradient_menu_band: Color::rgb(0x60, 0x74, 0x89),
        menu_band_top: Color::rgb(0x1C, 0x23, 0x2A),
    },
    inks: Inks {
        title: Color::rgb(0xFF, 0xFF, 0xFF),
        title_inactive: Color::rgb(0x41, 0x4F, 0x5D),
        title_shadow: Color::rgb(0x27, 0x34, 0x42),
        start_label: Color::rgb(0xFF, 0xFF, 0xFF),
        start_shadow: Color::rgb(0x22, 0x2F, 0x3C),
        bar_text: Color::rgb(0xFF, 0xFF, 0xFF),
        task_normal: Color::rgb(0xFF, 0xFF, 0xFF),
        task_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_checked: Color::rgb(0xFF, 0xFF, 0xFF),
        task_checked_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_pressed: Color::rgb(0xFF, 0xFF, 0xFF),
        greyed_label: Color::rgb(0x9E, 0x9F, 0x8F),
        group_label: Color::rgb(0x30, 0x58, 0x80),
        calendar_letters: Color::rgb(0x1B, 0x35, 0x50),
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
            rim: Color::rgb(0x5D, 0x6E, 0x80),
            inner: Color::rgb(0x82, 0x94, 0xA7),
            down: stops![0.0167: 0x708294, 0.05: 0x7D8FA2, 0.0833: 0x8EA0B3, 0.1167: 0x8698AB,
                0.15: 0x8193A6, 0.1833: 0x7D8FA2, 0.2167: 0x7D8EA1, 0.3167: 0x7F91A4,
                0.55: 0x8395A8, 0.8833: 0x8EA0B3, 0.9167: 0x889AAE, 0.95: 0x8193A6,
                0.9833: 0x748598],
            across: stops![0.0075: 0x6D7E91, 0.0224: 0x8193A6, 0.1119: 0x7E90A3, 0.8881: 0x7E90A3,
                0.9478: 0x8091A4, 0.9776: 0x8193A6, 0.9925: 0x6D7E91],
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xB4, 0xBF, 0xCA),
            inner: Color::rgb(0xC7, 0xD2, 0xDD),
            down: stops![0.0167: 0xBDC8D3, 0.05: 0xC6D1DC, 0.0833: 0xC9D4DF, 0.1167: 0xC6D1DC,
                0.1833: 0xC2CDD9, 0.4167: 0xC3CEDA, 0.75: 0xC8D3DF, 0.9167: 0xC9D4DF,
                0.95: 0xC6D0DC, 0.9833: 0xC0CBD6],
            across: stops![0.0075: 0xBBC5D1, 0.0224: 0xC3CEDA, 0.0821: 0xC2CDD9, 0.9179: 0xC2CDD9,
                0.9776: 0xC3CEDA, 0.9925: 0xBBC5D1],
            ..Face::BLANK
        },
    },
    max_caption: FrameFaces {
        normal: Face {
            down: stops![0.0192: 0x708194, 0.0577: 0x8A9CAF, 0.0962: 0x8193A6, 0.1346: 0x7D8FA2,
                0.1731: 0x7C8EA1, 0.5192: 0x8294A7, 0.8654: 0x8D9FB3, 0.9038: 0x889AAD,
                0.9423: 0x8193A6, 0.9808: 0x738598],
            across: stops![0.0075: 0x6A7C8E, 0.0224: 0x7B8C9F, 0.2612: 0x7C8EA0, 0.9627: 0x7B8DA0,
                0.9776: 0x7B8C9F, 0.9925: 0x6A7C8E],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.0192: 0xC0CAD6, 0.0577: 0xC6D1DC, 0.0962: 0xC9D3DF, 0.1346: 0xC6D1DC,
                0.2115: 0xC2CDD8, 0.4423: 0xC3CEDA, 0.9038: 0xC9D3DF, 0.9423: 0xC6D0DC,
                0.9808: 0xC0CBD6],
            across: stops![0.0075: 0xBEC9D4, 0.0224: 0xC4CFDA, 0.2612: 0xC3CED9, 0.9776: 0xC4CFDA,
                0.9925: 0xBEC9D4],
            ..Face::BLANK
        },
    },
    frame_left: FrameFaces {
        normal: Face {
            across: stops![ramps::FRAME_LEFT_NORMAL_ACROSS; 0x697B8D, 0x8698AB, 0x76889A, 0x697B8D],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0xBEC9D4, 0.375: 0xC7D2DD, 0.625: 0xC3CEDA, 0.875: 0xBEC9D4],
            ..Face::BLANK
        },
    },
    frame_right: FrameFaces {
        normal: Face {
            across: stops![0.125: 0x697B8D, 0.375: 0x76889A, 0.625: 0x8698AB, 0.875: 0x697B8D],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0xBEC9D4, 0.375: 0xC3CED9, 0.625: 0xC7D1DD, 0.875: 0xBEC9D4],
            ..Face::BLANK
        },
    },
    frame_bottom: FrameFaces {
        normal: Face {
            down: stops![0.125: 0x697B8D, 0.375: 0x76889A, 0.625: 0x8698AB, 0.875: 0x697B8D],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.125: 0xBEC9D5, 0.375: 0xC4CFDB, 0.625: 0xC7D2DD, 0.875: 0xBEC9D5],
            ..Face::BLANK
        },
    },
    min_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x62, 0x73, 0x85),
            down: stops![0.0238: 0x6F8193, 0.0714: 0x8A9CAF, 0.2143: 0x8496A9, 0.5476: 0x8092A5,
                0.8333: 0x7A8B9E, 0.881: 0x78899C, 0.9286: 0x748598, 0.9762: 0x6F8193],
            across: stops![0.0238: 0x718396, 0.0714: 0x8294A7, 0.1667: 0x8294A7, 0.2143: 0x8496A9,
                0.5476: 0x8495A8, 0.5952: 0x8294A7, 0.9286: 0x8294A7, 0.9762: 0x718396],
            mark: Some(Color::rgb(0xF5, 0xF5, 0xF5)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x5D, 0x6E, 0x80),
            down: stops![0.0238: 0x6F8193, 0.0714: 0x8D9FB2, 0.1667: 0x8D9FB2, 0.4048: 0x899BAE,
                0.5952: 0x8597AA, 0.8333: 0x7E90A3, 0.881: 0x7B8DA0, 0.9286: 0x76889A,
                0.9762: 0x6F8193],
            across: stops![0.0238: 0x728496, 0.0714: 0x899BAE, 0.1667: 0x899BAE, 0.2143: 0x8C9EB1,
                0.5476: 0x8B9DB0, 0.5952: 0x899BAE, 0.9286: 0x899BAE, 0.9762: 0x728496],
            mark: Some(Color::rgb(0xF5, 0xF5, 0xF5)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x55, 0x66, 0x78),
            down: stops![0.0238: 0x6C7D8F, 0.0714: 0x899BAE, 0.119: 0x77899C, 0.1667: 0x7A8C9E,
                0.4524: 0x8192A5, 0.6429: 0x8294A7, 0.7857: 0x8597AA, 0.881: 0x8C9EB1,
                0.9286: 0x8C9EB2, 0.9762: 0x6C7D8F],
            across: stops![0.0238: 0x647587, 0.0714: 0x788A9D, 0.119: 0x798A9D, 0.9286: 0x788A9D,
                0.9762: 0x647587],
            mark: Some(Color::rgb(0xF5, 0xF5, 0xF5)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xAE, 0xB9, 0xC4),
            down: stops![0.0238: 0xB7C1CD, 0.0714: 0xC5D0DB, 0.119: 0xC3CED9, 0.2143: 0xC1CCD7,
                0.5476: 0xBFCAD6, 0.7857: 0xBDC7D3, 0.9286: 0xBAC5D0, 0.9762: 0xB7C1CD],
            across: stops![0.0238: 0xB5BFCB, 0.0714: 0xBDC7D3, 0.2143: 0xBEC9D4, 0.9286: 0xBDC7D3,
                0.9762: 0xB5BFCB],
            mark: Some(Color::rgb(0x49, 0x57, 0x66)),
            ..Face::BLANK
        },
    },
    close_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x97, 0x44, 0x45),
            down: stops![0.0238: 0x974445, 0.0714: 0x8193A6, 0.119: 0x7B8D9F, 0.1667: 0x798B9E,
                0.2143: 0xDE9286, 0.2619: 0xDB8179, 0.8333: 0xBF625F, 0.881: 0xB85D5C,
                0.9286: 0x9B4753, 0.9762: 0x974445],
            across: stops![0.0238: 0x974445, 0.0714: 0xC9706A, 0.1667: 0xD2746C, 0.3095: 0xD0736D,
                0.3571: 0xC66762, 0.6429: 0xC66762, 0.6905: 0xD0736D, 0.8333: 0xD2746C,
                0.9286: 0xC9706A, 0.9762: 0x974445],
            mark: Some(Color::rgb(0xF5, 0xF5, 0xF5)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xAD, 0x51, 0x47),
            down: stops![0.0238: 0xAD5147, 0.0714: 0x8597AA, 0.119: 0x8193A6, 0.1667: 0x8092A5,
                0.2619: 0xF29B85, 0.3095: 0x7A8C9F, 0.5952: 0xE98973, 0.6905: 0xE17D6B,
                0.8333: 0xD87666, 0.881: 0xD06F60, 0.9286: 0xB24C4C, 0.9762: 0xAD5147],
            across: stops![0.0238: 0xAD5147, 0.0714: 0xE48871, 0.2143: 0x77889B, 0.3095: 0xEB8B75,
                0.3571: 0xE17E6A, 0.5: 0xE6846F, 0.6429: 0xE17E6A, 0.6905: 0xEB8B75,
                0.8333: 0x77889B, 0.9286: 0xE48871, 0.9762: 0xAD5147],
            mark: Some(Color::rgb(0xF5, 0xF5, 0xF5)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xAD, 0x51, 0x47),
            down: stops![0.0238: 0xAD5147, 0.0714: 0xB24C4C, 0.119: 0x8799AC, 0.1667: 0xDC7766,
                0.2619: 0xDC7967, 0.4048: 0xE78472, 0.5: 0x7B8C9F, 0.6905: 0x7C8EA0,
                0.7381: 0x7D8FA1, 0.8333: 0x8294A7, 0.881: 0x8395A8, 0.9286: 0x8799AC,
                0.9762: 0xAD5147],
            across: stops![0.0238: 0xAD5147, 0.0714: 0xE48871, 0.1667: 0x78899C, 0.3571: 0x77899C,
                0.4048: 0x798A9D, 0.5: 0xEB8E78, 0.5952: 0x798A9D, 0.6429: 0x77899C,
                0.8333: 0x78899C, 0.9286: 0xE48871, 0.9762: 0xAD5147],
            mark: Some(Color::rgb(0xF5, 0xF5, 0xF5)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xB8, 0x90, 0x92),
            down: stops![0.0238: 0xB89092, 0.0714: 0xBEC8D4, 0.119: 0xBAC5D0, 0.1667: 0xBAC4D0,
                0.2619: 0xB6C1CC, 0.8333: 0xD0A5A4, 0.881: 0xCCA1A2, 0.9286: 0xBB9299,
                0.9762: 0xB89092],
            across: stops![0.0238: 0xB89092, 0.0714: 0xB3BDC9, 0.1667: 0xDBB0AD, 0.3095: 0xDAB0AE,
                0.3571: 0xD4A8A7, 0.8333: 0xDBB0AD, 0.9286: 0xB3BDC9, 0.9762: 0xB89092],
            mark: Some(Color::rgb(0x49, 0x57, 0x66)),
            ..Face::BLANK
        },
    },
    taskbar: RestFaces {
        normal: Face {
            down: stops![0.0167: 0x77899B, 0.05: 0x899BAE, 0.0833: 0x90A2B5, 0.1167: 0x899BAE,
                0.15: 0x8294A7, 0.1833: 0x7D8EA1, 0.3833: 0x7F91A4, 0.4167: 0x8293A6,
                0.5167: 0x8395A8, 0.55: 0x8597AA, 0.5833: 0x8597AA, 0.6167: 0x8799AC,
                0.7167: 0x8A9CAF, 0.8833: 0x8C9EB1, 0.9167: 0x8C9EB1, 0.95: 0x8496A9,
                0.9833: 0x788A9C],
            ..Face::BLANK
        },
    },
    start_button: LitFaces {
        normal: Face {
            rim: Color::rgb(0x45, 0x5E, 0x6F),
            inner: Color::rgb(0x6E, 0x90, 0xA8),
            down: stops![0.0167: 0x507189, 0.05: 0x6A8BA3, 0.1167: 0x7594AA, 0.15: 0x8195A3,
                0.1833: 0x949596, 0.2167: 0x8595A1, 0.2833: 0x7A92A4, 0.4167: 0x618096,
                0.4833: 0x5E7D94, 0.5833: 0x5F7E95, 0.7167: 0x557892, 0.7833: 0x557891,
                0.85: 0x597A92, 0.95: 0x668297, 0.9833: 0x536C7F],
            across: stops![0.0052: 0x617C90, 0.0155: 0x5E7D93, 0.0979: 0x5D7C92, 0.1082: 0x5C7B91,
                0.7887: 0x5C7B91, 0.799: 0x5F7F96, 0.8814: 0x608098, 0.8918: 0x608097,
                0.9021: 0x5D7D93, 0.9227: 0x62839A, 0.933: 0x5F839C, 0.9433: 0x63869F,
                0.9536: 0x5B7D95, 0.9639: 0x547891, 0.9742: 0x51748C, 0.9845: 0x53738B,
                0.9948: 0x4D6F87],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x40, 0x5B, 0x6E),
            down: stops![0.0167: 0x4E6E84, 0.05: 0x668BA6, 0.0833: 0x6D94AF, 0.1167: 0x7299B5,
                0.15: 0x7E9BB0, 0.1833: 0x97999A, 0.2167: 0x819BAE, 0.25: 0x7A9BB3,
                0.2833: 0x7399B5, 0.35: 0x678EA9, 0.3833: 0x62849D, 0.4167: 0x5E7F96,
                0.4833: 0x5B7C93, 0.5833: 0x5C7C94, 0.6167: 0x5A7C95, 0.6833: 0x547892,
                0.7167: 0x517691, 0.7833: 0x517690, 0.8167: 0x527690, 0.8833: 0x577A92,
                0.95: 0x648BA6, 0.9833: 0x506B7F],
            across: stops![0.0052: 0x5D7A8E, 0.0155: 0x597A91, 0.0876: 0x597990, 0.1082: 0x58778E,
                0.7887: 0x58778E, 0.799: 0x5A7D96, 0.8196: 0x5A7D96, 0.8711: 0x5A7E98,
                0.9021: 0x567992, 0.9124: 0x587A92, 0.9227: 0x597E98, 0.933: 0x597F9A,
                0.9433: 0x6086A2, 0.9536: 0x557891, 0.9639: 0x4F728B, 0.9742: 0x4D7088,
                0.9845: 0x4F6F87, 0.9948: 0x496A82],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x47, 0x58, 0x64),
            down: stops![0.0167: 0x495761, 0.05: 0x5C6973, 0.1167: 0x6A8090, 0.15: 0x758591,
                0.1833: 0x878888, 0.2167: 0x798792, 0.2833: 0x6F8493, 0.4167: 0x5D6F7C,
                0.4833: 0x5A6D7A, 0.5833: 0x5B6D7B, 0.75: 0x516777, 0.8167: 0x536776,
                0.8833: 0x586A77, 0.95: 0x5D7587, 0.9833: 0x51626F],
            across: stops![0.0052: 0x5C6B76, 0.1082: 0x576A77, 0.7887: 0x576A77, 0.799: 0x596C7A,
                0.8918: 0x5A6D7B, 0.9021: 0x5A6C79, 0.9433: 0x5E7382, 0.9536: 0x586B79,
                0.9742: 0x4F6473, 0.9845: 0x516270, 0.9948: 0x495E6D],
            ..Face::BLANK
        },
    },
    task_button: TaskButtonFaces {
        normal: Face {
            down: stops![0.02: 0x7E90A3, 0.06: 0x8FA2B5, 0.18: 0x8FA1B5, 0.54: 0x8698AB,
                0.9: 0x8698AB, 0.94: 0x798B9D, 0.98: 0x798B9D],
            across: stops![0.0278: 0x8698AB, 0.0833: 0x7D8FA1, 0.1389: 0x91A3B7, 0.1944: 0x889AAD,
                0.8611: 0x889AAD, 0.9167: 0x91A3B7, 0.9722: 0x7D8FA1],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.02: 0x758799, 0.06: 0x90A2B6, 0.1: 0x899BAF, 0.34: 0x8A9CAF,
                0.54: 0x8FA1B4, 0.66: 0x90A2B6, 0.9: 0x90A2B6, 0.94: 0x738597, 0.98: 0x77899C],
            across: stops![0.0278: 0x8597AA, 0.0833: 0x738497, 0.1389: 0x90A2B5, 0.1944: 0x8C9EB1,
                0.8611: 0x8C9EB1, 0.9167: 0x90A2B5, 0.9722: 0x738497],
            ..Face::BLANK
        },
        checked: Face {
            down: stops![0.02: 0x5F7082, 0.06: 0x5A6A7C, 0.1: 0x5F7082, 0.5: 0x647588,
                0.9: 0x67788A, 0.94: 0x617285, 0.98: 0x617285],
            across: stops![0.0278: 0x738598, 0.0833: 0x627385, 0.1389: 0x627385, 0.1944: 0x657689,
                0.8611: 0x657689, 0.9167: 0x627385, 0.9722: 0x627385],
            ..Face::BLANK
        },
        checked_hot: Face {
            down: stops![0.02: 0x6C7D90, 0.06: 0x66788A, 0.1: 0x6C7D8F, 0.5: 0x718295,
                0.9: 0x738597, 0.94: 0x6E7F92, 0.98: 0x6E7F92],
            across: stops![0.0278: 0x7A8B9E, 0.0833: 0x6D7F91, 0.1389: 0x6D7F91, 0.1944: 0x718295,
                0.8611: 0x718295, 0.9167: 0x6D7F91, 0.9722: 0x6D7F91],
            ..Face::BLANK
        },
    },
    tray_area: RestFaces {
        normal: Face {
            down: stops![0.0167: 0x90A2B5, 0.1167: 0x90A2B5, 0.4167: 0x8798AC, 0.7167: 0x8698AB,
                0.85: 0x8496A9, 0.9167: 0x8092A5, 0.9833: 0x728396],
            across: stops![0.125: 0x6B7C8F, 0.375: 0x8496A9, 0.625: 0x8294A7, 0.875: 0x8294A7],
            ..Face::BLANK
        },
    },
    push_button: PushButtonFaces {
        normal: Face {
            halo: Some((Color::rgb(0x81, 0x71, 0x4A), 29)),
            down: stops![0.0652: 0x183959, 0.1087: 0xFFFFFF, 0.3261: 0xF8FCFE, 0.4565: 0xEFF0FC,
                0.6304: 0xD4DAE2, 0.7174: 0xD0D8E0, 0.8913: 0xBEC7D0, 0.9348: 0x183959,
                0.9783: 0xFEFFFF],
            across: stops![0.02: 0x183959, 0.0333: 0xFFFFFF, 0.0467: 0xEBEDF8, 0.9533: 0xEBEDF8,
                0.9667: 0xFFFFFF, 0.98: 0x183959],
            ..Face::BLANK
        },
        hot: Face {
            halo: Some((Color::rgb(0xFF, 0xFF, 0xFF), 29)),
            down: stops![0.0652: 0x183959, 0.1087: 0xFFF2CD, 0.1522: 0xF6DE9F, 0.1957: 0xFEFDFD,
                0.413: 0xF8FCFE, 0.5435: 0xEFF0FC, 0.7174: 0xD4DAE2, 0.8043: 0xD0D8E0,
                0.8478: 0xECBF65, 0.8913: 0xD4A450, 0.9348: 0x183959, 0.9783: 0xFFFFFF],
            across: stops![0.02: 0x183959, 0.0333: 0xF3D48A, 0.0467: 0xF3D68D, 0.06: 0xF5F5FD,
                0.94: 0xF5F5FD, 0.9533: 0xF3D78E, 0.9667: 0xF3D48A, 0.98: 0x183959],
            ..Face::BLANK
        },
        pressed: Face {
            halo: Some((Color::rgb(0xFF, 0xFF, 0xFF), 29)),
            down: stops![0.0652: 0x183959, 0.1087: 0xFFFFFF, 0.1522: 0xA4ACB5, 0.587: 0xD9D9E4,
                0.7174: 0xF5F6FE, 0.8913: 0xFFFFFF, 0.9348: 0x183959, 0.9783: 0xFFFFFF],
            across: stops![0.02: 0x183959, 0.0333: 0xFFFFFF, 0.0467: 0xCACCD7, 0.9533: 0xCACCD7,
                0.9667: 0xFFFFFF, 0.98: 0x183959],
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
            down: stops![0.0652: 0x183959, 0.1087: 0xD4E3F3, 0.1522: 0xBED1E6, 0.1957: 0xFEFDFD,
                0.4565: 0xEFF0FC, 0.6304: 0xD4DAE2, 0.8043: 0xC5CED7, 0.8478: 0x8BA9CA,
                0.8913: 0x5089C3, 0.9348: 0x183959, 0.9783: 0xFEFFFF],
            across: stops![0.02: 0x183959, 0.0333: 0xA3BCD6, 0.0467: 0xFFFFFF, 0.06: 0xEBEDF8,
                0.94: 0xEBEDF8, 0.9533: 0xFFFFFF, 0.9667: 0xA4BDD7, 0.98: 0x183959],
            ..Face::BLANK
        },
    },
    check_box: CheckBoxFaces {
        normal: Face {
            rim: Color::rgb(0x2F, 0x4B, 0x68),
            down: stops![ramps::CHECK_BOX_NORMAL_DOWN; 0x2F4B68, 0xDFDFDA, 0xF9FBF8, 0x2F4B68],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x2F, 0x4B, 0x68),
            down: stops![ramps::CHECK_BOX_HOT_DOWN; 0x2F4B68, 0xF5DC9B, 0xF4DA97, 0xE6E6E3,
                0xE6E6E3, 0xEEC574, 0xEEC370, 0x2F4B68],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x2F, 0x4B, 0x68),
            down: stops![ramps::CHECK_BOX_PRESSED_DOWN; 0x2F4B68, 0xB4B5AB, 0xE5E5D5, 0x2F4B68],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC8, 0xC7, 0xB9),
            down: stops![0.0385: 0xC8C7B9],
            ..Face::BLANK
        },
        normal_checked: Face {
            rim: Color::rgb(0x2F, 0x4B, 0x68),
            down: stops![ramps::CHECK_BOX_NORMAL_CHECKED_DOWN; 0x2F4B68, 0xDFDFDA, 0xF9FBF8,
                0x2F4B68],
            mark: Some(Color::rgb(0x57, 0x94, 0x55)),
            ..Face::BLANK
        },
        hot_checked: Face {
            rim: Color::rgb(0x2F, 0x4B, 0x68),
            down: stops![ramps::CHECK_BOX_HOT_CHECKED_DOWN; 0x2F4B68, 0xF5DC9B, 0xF4DA97, 0xE6E6E3,
                0xE6E6E3, 0xEEC574, 0xEEC370, 0x2F4B68],
            mark: Some(Color::rgb(0xF2, 0xD6, 0x91)),
            ..Face::BLANK
        },
        pressed_checked: Face {
            rim: Color::rgb(0x2F, 0x4B, 0x68),
            down: stops![ramps::CHECK_BOX_PRESSED_CHECKED_DOWN; 0x2F4B68, 0xB4B5AB, 0xE5E5D5,
                0x2F4B68],
            mark: Some(Color::rgb(0x47, 0x7A, 0x45)),
            ..Face::BLANK
        },
        disabled_checked: Face {
            rim: Color::rgb(0xC8, 0xC7, 0xB9),
            down: stops![0.0385: 0xC8C7B9],
            mark: Some(Color::rgb(0xC8, 0xC7, 0xB9)),
            ..Face::BLANK
        },
        normal_mixed: Face {
            rim: Color::rgb(0x2F, 0x4B, 0x68),
            down: stops![ramps::CHECK_BOX_NORMAL_MIXED_DOWN; 0x2F4B68, 0xDFDFDA, 0xF9FBF8,
                0x2F4B68],
            mark: Some(Color::rgb(0x8A, 0xB8, 0x8A)),
            ..Face::BLANK
        },
        hot_mixed: Face {
            rim: Color::rgb(0x2F, 0x4B, 0x68),
            down: stops![ramps::CHECK_BOX_HOT_MIXED_DOWN; 0x2F4B68, 0xF5DC9B, 0xF4DA97, 0xE6E6E3,
                0xE6E6E3, 0xEEC574, 0xEEC370, 0x2F4B68],
            mark: Some(Color::rgb(0x57, 0x94, 0x55)),
            ..Face::BLANK
        },
    },
    radio: RadioFaces {
        normal: Face {
            rim: Color::rgb(0x2C, 0x48, 0x65),
            down: stops![ramps::RADIO_NORMAL_DOWN; 0x314D69, 0x708296, 0xDFDFDA, 0xF5F7F4, 0x788A9E,
                0x334E6A],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x2C, 0x48, 0x65),
            down: stops![0.0385: 0x314D6A, 0.1154: 0x6E8581, 0.1923: 0xF4D799, 0.2692: 0xEFD6A7,
                0.3462: 0xF1D1A1, 0.4231: 0xE8C69B, 0.5: 0xF1ECD2, 0.5769: 0xE7C293,
                0.6538: 0xEECA8C, 0.7308: 0xEACC8E, 0.8077: 0xEEC373, 0.8846: 0x6C7764,
                0.9615: 0x334E6A],
            mark: Some(Color::rgb(0xF0, 0xF0, 0xDE)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x2C, 0x48, 0x65),
            down: stops![ramps::RADIO_PRESSED_DOWN; 0x314D6A, 0x667687, 0xB5B5AF, 0xD1D0C3,
                0xDEDDCE, 0x748495, 0x334E6A],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC8, 0xC7, 0xB9),
            down: stops![ramps::RADIO_DISABLED_DOWN; 0xC8C7B9],
            ..Face::BLANK
        },
        normal_checked: Face {
            rim: Color::rgb(0x2C, 0x48, 0x65),
            down: stops![ramps::RADIO_NORMAL_CHECKED_DOWN; 0x314D69, 0x708296, 0xDFDFDA, 0xF5F7F4,
                0x788A9E, 0x334E6A],
            mark: Some(Color::rgb(0x76, 0xB8, 0x74)),
            ..Face::BLANK
        },
        hot_checked: Face {
            rim: Color::rgb(0x2C, 0x48, 0x65),
            down: stops![0.0385: 0x314D6A, 0.1154: 0x6E8581, 0.1923: 0xF4D799, 0.2692: 0xEFD6A7,
                0.3462: 0xEEE2AD, 0.4231: 0xECDCAB, 0.5: 0xF1ECD2, 0.5769: 0xEBDBA7,
                0.7308: 0xECC989, 0.8077: 0xEEC373, 0.8846: 0x6C7764, 0.9615: 0x334E6A],
            mark: Some(Color::rgb(0x75, 0xB7, 0x72)),
            ..Face::BLANK
        },
        pressed_checked: Face {
            rim: Color::rgb(0x2C, 0x48, 0x65),
            down: stops![ramps::RADIO_PRESSED_CHECKED_DOWN; 0x314D6A, 0x667687, 0xB5B5AF, 0xD1D0C3,
                0xDEDDCE, 0x748495, 0x334E6A],
            mark: Some(Color::rgb(0x70, 0xAE, 0x6E)),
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
            down: stops![0.0294: 0xB3B3BC, 0.0882: 0xFFFFFF, 0.1471: 0xFFFFFF, 0.5588: 0xC6CDD4,
                0.8529: 0xC5CCD4, 0.9118: 0xD8D8E3, 0.9706: 0x979DA4],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0x8E949B, 0.1471: 0xFFFFFF, 0.9118: 0xFFFFFF,
                0.9706: 0x8E949B],
            mark: Some(Color::rgb(0x3D, 0x3B, 0x3B)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0x596363, 0.0882: 0xFFFFFF, 0.3824: 0xFBFAFF, 0.6176: 0xC9D2DC,
                0.8529: 0xC8D1DB, 0.9118: 0xD8D8E3, 0.9706: 0x596363],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0x596363, 0.1471: 0xFFFFFF, 0.9118: 0xFFFFFF,
                0.9706: 0x596363],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0x596363, 0.0882: 0xF5F6FE, 0.1471: 0xB7C3D0, 0.3824: 0xFFFFFF,
                0.8529: 0xFFFFFF, 0.9118: 0xA3B1C0, 0.9706: 0x596363],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0x596363, 0.1471: 0xFFFFFF, 0.2059: 0xC9D3DE,
                0.8529: 0xC9D3DE, 0.9118: 0xFFFFFF, 0.9706: 0x596363],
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
                0.6176: 0xC6CDD4, 0.8529: 0xC5CCD4, 0.9118: 0xD8D8E3, 0.9706: 0x979DA4],
            across: stops![0.0294: 0x8E949B, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x8E949B],
            mark: Some(Color::rgb(0x3D, 0x3B, 0x3B)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0x596363, 0.1471: 0xFFFFFF, 0.4412: 0xFBFAFF,
                0.6765: 0xC9D2DC, 0.8529: 0xC8D1DB, 0.9118: 0xD8D8E3, 0.9706: 0x596363],
            across: stops![0.0294: 0x596363, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x596363],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0x596363, 0.1471: 0xF5F6FE, 0.2059: 0xB7C3D0,
                0.4412: 0xFEFDFD, 0.8529: 0xFFFFFF, 0.9118: 0xA3B1C0, 0.9706: 0x596363],
            across: stops![0.0294: 0x596363, 0.0882: 0xFFFFFF, 0.1471: 0xB7C3D0, 0.8529: 0xB7C3D0,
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
                0.9318: 0xCAD1D8, 0.9773: 0x969DA4],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0x8E949B, 0.1471: 0xFFFFFF, 0.2647: 0xECEBF0,
                0.4412: 0xE8E6ED, 0.7941: 0xC6CDD4, 0.8529: 0xC7CED5, 0.9118: 0xFFFFFF,
                0.9706: 0x8E949B],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0227: 0x596363, 0.0682: 0xFFFFFF, 0.1136: 0xECEBF3, 0.8864: 0xEDECF4,
                0.9318: 0xCDD4DC, 0.9773: 0x596363],
            across: stops![0.0294: 0xE8EDF8, 0.0882: 0x596363, 0.1471: 0xFFFFFF, 0.4412: 0xEBECF3,
                0.7941: 0xC2CBD4, 0.8529: 0xC4CCD5, 0.9118: 0xFFFFFF, 0.9706: 0x596363],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0227: 0x596363, 0.0682: 0xFFFFFF, 0.1136: 0xECEBF3, 0.8864: 0xEDECF4,
                0.9318: 0xCDD4DC, 0.9773: 0x596363],
            across: stops![0.0294: 0xE8EDF8, 0.0882: 0x596363, 0.1471: 0xFFFFFF, 0.4412: 0xEBECF3,
                0.7941: 0xC2CBD4, 0.8529: 0xC4CCD5, 0.9118: 0xFFFFFF, 0.9706: 0x596363],
            ..Face::BLANK
        },
        disabled: Face {
            down: stops![0.0227: 0xB5B5BD, 0.0682: 0xFFFFFF, 0.1136: 0xE8E6ED, 0.8864: 0xE7E7EE,
                0.9318: 0xCAD1D8, 0.9773: 0x969DA4],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0x8E949B, 0.1471: 0xFFFFFF, 0.2647: 0xECEBF0,
                0.4412: 0xE8E6ED, 0.7941: 0xC6CDD4, 0.8529: 0xC7CED5, 0.9118: 0xFFFFFF,
                0.9706: 0x8E949B],
            ..Face::BLANK
        },
    },
    scroll_thumb_h: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xEAEAE7, 0.0882: 0xB5B5BD, 0.1471: 0xFFFFFF, 0.2647: 0xECEBF0,
                0.4412: 0xE8E6ED, 0.7353: 0xC8CFD6, 0.8529: 0xC7CED5, 0.9118: 0xC1C8D0,
                0.9706: 0x979DA4],
            across: stops![0.0227: 0x8E949B, 0.0682: 0xFFFFFF, 0.1136: 0xE8E6ED, 0.1591: 0xE7E8EF,
                0.8864: 0xE7E7EE, 0.9318: 0xFFFFFF, 0.9773: 0x8E949B],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xEAEAE7, 0.0882: 0x596363, 0.1471: 0xFFFFFF, 0.4412: 0xEDECF4,
                0.7353: 0xC5CDD6, 0.9118: 0xBCC5CE, 0.9706: 0x596363],
            across: stops![0.0227: 0x596363, 0.0682: 0xFFFFFF, 0.1136: 0xEDECF4, 0.1591: 0xEBECF3,
                0.8864: 0xECEBF3, 0.9318: 0xFFFFFF, 0.9773: 0x596363],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xEAEAE7, 0.0882: 0x596363, 0.1471: 0xFFFFFF, 0.4412: 0xEDECF4,
                0.7353: 0xC5CDD6, 0.9118: 0xBCC5CE, 0.9706: 0x596363],
            across: stops![0.0227: 0x596363, 0.0682: 0xFFFFFF, 0.1136: 0xEDECF4, 0.1591: 0xEBECF3,
                0.8864: 0xECEBF3, 0.9318: 0xFFFFFF, 0.9773: 0x596363],
            ..Face::BLANK
        },
        disabled: Face {
            down: stops![0.0294: 0xEAEAE7, 0.0882: 0xB5B5BD, 0.1471: 0xFFFFFF, 0.2647: 0xECEBF0,
                0.4412: 0xE8E6ED, 0.7353: 0xC8CFD6, 0.8529: 0xC7CED5, 0.9118: 0xC1C8D0,
                0.9706: 0x979DA4],
            across: stops![0.0227: 0x8E949B, 0.0682: 0xFFFFFF, 0.1136: 0xE8E6ED, 0.1591: 0xE7E8EF,
                0.8864: 0xE7E7EE, 0.9318: 0xFFFFFF, 0.9773: 0x8E949B],
            ..Face::BLANK
        },
    },
    scroll_grip_v: ScrollGripFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0625: 0xFFFFFF, 0.1875: 0x8B929A],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0625: 0xFFFFFF, 0.1875: 0x8B929A],
            ..Face::BLANK
        },
        disabled: Some(Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0625: 0xFFFFFF, 0.1875: 0x8B929A],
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
            across: stops![0.0294: 0xBAC4CE, 0.0882: 0xD1D5E2, 0.7941: 0xF7F6FD, 0.9118: 0xF7F6FD,
                0.9706: 0xBAC4CE],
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
            down: stops![0.0294: 0xBAC4CE, 0.0882: 0xD1D5E2, 0.7941: 0xF7F6FD, 0.9118: 0xF7F6FD,
                0.9706: 0xBAC4CE],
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
        normal: Face { rim: Color::rgb(0x86, 0x97, 0xA9), ..Face::BLANK },
        disabled: Face {
            rim: Color::rgb(0xC7, 0xC6, 0xB8),
            inner: Color::rgb(0xF5, 0xF4, 0xE9),
            ..Face::BLANK
        },
    }),
    combo_drop: LitGreyedFaces {
        normal: Face {
            down: stops![0.0263: 0xB2B2BC, 0.0789: 0xFFFFFF, 0.1316: 0xFFFFFF, 0.2895: 0xF4F6F7,
                0.4474: 0xD8D8E3, 0.6053: 0xC6CDD4, 0.8684: 0xC5CCD4, 0.9211: 0xD8D8E3,
                0.9737: 0x979DA4],
            across: stops![0.0294: 0x8E949B, 0.0882: 0xFFFFFF, 0.1471: 0xF4F6F7, 0.8529: 0xF4F6F7,
                0.9118: 0xFFFFFF, 0.9706: 0x8E949B],
            mark: Some(Color::rgb(0x3D, 0x3B, 0x3B)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0263: 0x596363, 0.0789: 0xFFFFFF, 0.3947: 0xFBFAFF, 0.6579: 0xC9D2DC,
                0.8684: 0xC8D1DB, 0.9211: 0xD8D8E3, 0.9737: 0x596363],
            across: stops![0.0294: 0x596363, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x596363],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0263: 0x414646, 0.0789: 0xF5F6FE, 0.1316: 0xB7C3D0, 0.2368: 0xD7DEE5,
                0.2895: 0xD7DEE5, 0.3947: 0xFEFDFD, 0.4474: 0xFFFFFF, 0.8684: 0xFFFFFF,
                0.9211: 0xA3B1C0, 0.9737: 0x414646],
            across: stops![0.0294: 0x414646, 0.0882: 0xFFFFFF, 0.1471: 0xDDE1EF, 0.2059: 0xD7DEE5,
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
            rim: Color::rgb(0x97, 0xA1, 0xAC),
            down: stops![0.0833: 0xFFFFFF, 0.3056: 0xFFFFFF, 0.4722: 0xF1F0FD, 0.5278: 0xE5ECF4,
                0.5833: 0xE5ECF3, 0.6944: 0xD9E1EA, 0.75: 0xD6DEE6, 0.9167: 0xBEC9D4,
                0.9722: 0xB5C1CE],
            across: stops![0.0: 0xFFFFFF],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x96, 0x9D, 0xA1),
            down: stops![0.0833: 0xF5D371, 0.1666: 0xF5D270, 0.1667: 0xFFFFFF, 0.3056: 0xFFFFFF,
                0.4722: 0xF1F0FD, 0.5278: 0xE5ECF4, 0.5833: 0xE5ECF3, 0.8056: 0xCFD8E1,
                0.9722: 0xB5C1CE],
            across: stops![0.0: 0xFFFFFF],
            mark: Some(Color::rgb(0xD7, 0x99, 0x56)),
            ..Face::BLANK
        },
        checked: Face {
            rim: Color::rgb(0x8E, 0x98, 0x9A),
            down: stops![ramps::TAB_ITEM_CHECKED_DOWN; 0xF5D371, 0xF5D270, 0xFCFEFE, 0xFCFEFE],
            across: stops![ramps::TAB_ITEM_CHECKED_ACROSS; 0xFFFFFF],
            mark: Some(Color::rgb(0xD7, 0x99, 0x56)),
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
        down: stops![0.0714: 0x96A9BC, 0.2143: 0xA8C6E6, 0.3571: 0xA8C6E6, 0.5: 0x7A97B6,
            0.9286: 0x9CBADA],
        ..Face::BLANK
    },
    trackbar_track: Face {
        down: stops![ramps::TRACKBAR_TRACK_NORMAL_DOWN; 0x9B9A97, 0xF3F1E8, 0xEFEFDF, 0xFFFFFF],
        ..Face::BLANK
    },
    trackbar_thumb: LitGreyedFaces {
        normal: Face {
            rim: Color::rgb(0xB9, 0xC0, 0xC7),
            down: stops![0.0238: 0xB9C0C7, 0.0714: 0x90B5DD, 0.1667: 0x7599BF],
            across: stops![0.0455: 0xB9C0C7, 0.1364: 0xCDD4DB, 0.2273: 0xFFFFFF, 0.3182: 0xF0F1F0,
                0.4091: 0xD3D3DF, 0.5909: 0xD3D3DF, 0.6818: 0xC5C4D1, 0.7727: 0xC5C4D1,
                0.8636: 0xB6B4C2, 0.9545: 0x7B828B],
            mark: Some(Color::rgb(0x55, 0x78, 0x9D)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xB9, 0xC0, 0xC7),
            down: stops![0.0238: 0xB9C0C7, 0.0714: 0xF2D28E, 0.1667: 0xEDC067],
            across: stops![0.0455: 0xB9C0C7, 0.1364: 0xCDD4DB, 0.2273: 0xFFFFFF, 0.3182: 0xF0F1F0,
                0.4091: 0xD3D3DF, 0.5909: 0xD3D3DF, 0.6818: 0xC5C4D1, 0.7727: 0xC5C4D1,
                0.8636: 0xB6B4C2, 0.9545: 0x7B828B],
            mark: Some(Color::rgb(0xB7, 0x96, 0x51)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB9, 0xC0, 0xC7),
            down: stops![0.0238: 0xB9C0C7, 0.0714: 0x7CA0C7, 0.1667: 0x587BA0],
            across: stops![0.0455: 0xB9C0C7, 0.1364: 0xCDD4DB, 0.2273: 0xFFFFFF, 0.3182: 0xF0F1F0,
                0.4091: 0xD3D3DF, 0.5909: 0xD3D3DF, 0.6818: 0xC5C4D1, 0.7727: 0xC5C4D1,
                0.8636: 0xB6B4C2, 0.9545: 0x7B828B],
            mark: Some(Color::rgb(0x3E, 0x61, 0x84)),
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
            rim: Color::rgb(0xB9, 0xC0, 0xC7),
            down: stops![0.0455: 0xB9C0C7, 0.1364: 0xCDD4DB, 0.2273: 0xFFFFFF, 0.5: 0xCDD4DB,
                0.5909: 0xD3D3DF, 0.6818: 0xC5C4D1, 0.7727: 0xC5C4D1, 0.8636: 0xB6B4C2,
                0.9545: 0x7B828B],
            across: stops![ramps::TRACKBAR_THUMB_V_NORMAL_ACROSS; 0xB9C0C7, 0x94BAE1, 0x89AFD6,
                0xD3D1DF, 0xD3D1DF, 0x6C91B7, 0x5C80A5, 0x7B828B],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xB9, 0xC0, 0xC7),
            down: stops![0.0455: 0xB9C0C7, 0.1364: 0xCDD4DB, 0.2273: 0xFFFFFF, 0.5: 0xCDD4DB,
                0.5909: 0xD3D3DF, 0.6818: 0xC5C4D1, 0.7727: 0xC5C4D1, 0.8636: 0xB6B4C2,
                0.9545: 0x7B828B],
            across: stops![ramps::TRACKBAR_THUMB_V_HOT_ACROSS; 0xB9C0C7, 0xF2D28E, 0xF0CB7B,
                0xD3D1DF, 0xD3D1DF, 0xD6AD5D, 0xBB9953, 0x7B828B],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB9, 0xC0, 0xC7),
            down: stops![0.0455: 0xB9C0C7, 0.1364: 0xCDD4DB, 0.2273: 0xFFFFFF, 0.5: 0xCDD4DB,
                0.5909: 0xD3D3DF, 0.6818: 0xC5C4D1, 0.7727: 0xC5C4D1, 0.8636: 0xB6B4C2,
                0.9545: 0x7B828B],
            across: stops![ramps::TRACKBAR_THUMB_V_PRESSED_ACROSS; 0xB9C0C7, 0x7CA0C7, 0x6A8EB4,
                0xD3D1DF, 0xD3D1DF, 0x4C6F94, 0x426488, 0x7B828B],
            ..Face::BLANK
        },
    },
    spin_up: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0xB2B2BC, 0.1875: 0xFFFFFF, 0.3125: 0xFFFFFF, 0.5625: 0xC5CCD4,
                0.6875: 0xC5CCD4, 0.8125: 0xD8D8E3, 0.9375: 0x979DA4],
            across: stops![0.0333: 0x8E949B, 0.1: 0xD5D5DA, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xD5D5DA, 0.9667: 0x8E949B],
            mark: Some(Color::rgb(0x3D, 0x3B, 0x3B)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0x596363, 0.1875: 0xFFFFFF, 0.3125: 0xFFFFFF, 0.4375: 0xEFEEF9,
                0.5625: 0xC8D1DB, 0.8125: 0xD8D8E3, 0.9375: 0x596363],
            across: stops![0.0333: 0x596363, 0.1: 0xD5D5DA, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xD5D5DA, 0.9667: 0x596363],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x596363, 0.1875: 0xF5F6FE, 0.3125: 0xB7C3D0, 0.4375: 0xFEFDFD,
                0.5625: 0xFFFFFF, 0.6875: 0xFFFFFF, 0.8125: 0xA3B1C0, 0.9375: 0x596363],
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
                0.6875: 0xC5CCD4, 0.8125: 0xD8D8E3, 0.9375: 0x979DA4],
            across: stops![0.0333: 0x8E949B, 0.1: 0xD5D5DA, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xD5D5DA, 0.9667: 0x8E949B],
            mark: Some(Color::rgb(0x3D, 0x3B, 0x3B)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0x596363, 0.1875: 0xFFFFFF, 0.5625: 0xFFFFFF, 0.6875: 0xC8D1DB,
                0.8125: 0xD8D8E3, 0.9375: 0x596363],
            across: stops![0.0333: 0x596363, 0.1: 0xD5D5DA, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xD5D5DA, 0.9667: 0x596363],
            mark: Some(Color::rgb(0x1F, 0x1F, 0x20)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x596363, 0.1875: 0xF5F6FE, 0.3125: 0xB7C3D0, 0.5625: 0xD7DEE5,
                0.6875: 0xFFFFFF, 0.8125: 0xA3B1C0, 0.9375: 0x596363],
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
            rim: Color::rgb(0x62, 0x73, 0x85),
            down: stops![0.0238: 0x6F8193, 0.0714: 0x8A9CAF, 0.2143: 0x8496A9, 0.5476: 0x8092A5,
                0.8333: 0x7A8B9E, 0.881: 0x78899C, 0.9286: 0x748598, 0.9762: 0x6F8193],
            across: stops![0.0238: 0x6F8093, 0.0714: 0x8091A4, 0.4048: 0x7F91A4, 0.4524: 0x78899C,
                0.5: 0x788A9D, 0.5476: 0x7C8EA1, 0.6905: 0x8092A4, 0.9286: 0x8091A4,
                0.9762: 0x6F8093],
            mark: Some(Color::rgb(0xF5, 0xF5, 0xF5)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x5D, 0x6E, 0x80),
            down: stops![0.0238: 0x6F8193, 0.0714: 0x8D9FB2, 0.1667: 0x8D9FB2, 0.4048: 0x899BAE,
                0.5952: 0x8597AA, 0.8333: 0x7E90A3, 0.881: 0x7B8DA0, 0.9286: 0x76889A,
                0.9762: 0x6F8193],
            across: stops![0.0238: 0x708194, 0.0714: 0x8799AC, 0.3571: 0x8697AB, 0.4048: 0x8799AC,
                0.4524: 0x7C8EA0, 0.5: 0x7D8FA2, 0.5476: 0x8395A8, 0.6905: 0x8799AC,
                0.9286: 0x8799AC, 0.9762: 0x708194],
            mark: Some(Color::rgb(0xF5, 0xF5, 0xF5)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x55, 0x66, 0x78),
            down: stops![0.0238: 0x6C7D8F, 0.0714: 0x899BAE, 0.119: 0x77899C, 0.1667: 0x7A8C9E,
                0.4524: 0x8192A5, 0.6429: 0x8294A7, 0.7857: 0x8597AA, 0.881: 0x8C9EB1,
                0.9286: 0x8C9EB2, 0.9762: 0x6C7D8F],
            across: stops![0.0238: 0x67798B, 0.0714: 0x7C8EA1, 0.4048: 0x7E8FA2, 0.4524: 0x76879A,
                0.5: 0x78899C, 0.5476: 0x7F91A4, 0.6905: 0x7C8EA1, 0.9286: 0x7C8EA1,
                0.9762: 0x67798B],
            mark: Some(Color::rgb(0xF5, 0xF5, 0xF5)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xAE, 0xB9, 0xC4),
            down: stops![0.0238: 0xB7C1CD, 0.0714: 0xC5D0DB, 0.119: 0xC3CED9, 0.2143: 0xC1CCD7,
                0.5476: 0xBFCAD6, 0.7857: 0xBDC7D3, 0.9286: 0xBAC5D0, 0.9762: 0xB7C1CD],
            across: stops![0.0238: 0xB5C0CB, 0.0714: 0xBDC8D4, 0.119: 0xBEC9D4, 0.4048: 0xBEC8D4,
                0.4524: 0xBAC4D0, 0.6905: 0xBEC9D4, 0.9286: 0xBDC8D4, 0.9762: 0xB5C0CB],
            mark: Some(Color::rgb(0x49, 0x57, 0x66)),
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
            rim: Color::rgb(0x86, 0x91, 0x9C),
            down: stops![ramps::TOOLBAR_BUTTON_CHECKED_DOWN; 0x86919C, 0xFFFFFF, 0xFFFFFF,
                0x86919C],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_ACROSS; 0x86919C, 0xFFFFFF, 0xFFFFFF,
                0x86919C],
            ..Face::BLANK
        },
        checked_hot: Face {
            rim: Color::rgb(0x86, 0x91, 0x9C),
            down: stops![0.0132: 0x86919C, 0.0395: 0xFFFFFF, 0.9079: 0xFCFAF9, 0.9605: 0xE3DDD7,
                0.9868: 0x86919C],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_HOT_ACROSS; 0x86919C, 0xFFFEFE, 0xFEFDFD,
                0xF2F0EC, 0x86919C],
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
            down: stops![0.025: 0xF9FCFD, 0.825: 0xF9FCFD, 0.975: 0xB6BEC6],
            across: stops![0.0278: 0xF9FCFD, 0.8611: 0xF9FCFD, 0.9167: 0xAEB6BF, 0.9722: 0xFFFEFE],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.025: 0xFFFEFE, 0.825: 0xFFFEFE, 0.875: 0xE6B659, 0.925: 0xEFCC76,
                0.975: 0xECC060],
            across: stops![0.0278: 0xFFFEFE],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x76, 0x82, 0x8E),
            down: stops![0.025: 0xB3BAC1, 0.125: 0xF1F0F5, 0.925: 0xF1F0F5, 0.975: 0x76828E],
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
            inner: Color::rgb(0xCB, 0xD9, 0xE7),
            down: stops![ramps::TASK_PANE_NORMAL_DOWN; 0xCCD9E8, 0xC4D1E0],
            ..Face::BLANK
        },
    },
    task_group_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0xE2, 0xF0, 0xFF),
            down: stops![0.1667: 0xDCE9F8],
            across: stops![0.0027: 0xE3F0FE, 0.9973: 0xD2E0EF],
            ..Face::BLANK
        },
    },
    task_group_body: RestFaces {
        normal: Face {
            rim: Color::rgb(0xE3, 0xF0, 0xFE),
            across: stops![ramps::TASK_GROUP_BODY_NORMAL_ACROSS; 0xE3F0FE, 0xDDEAF9, 0xE3F0FE],
            ..Face::BLANK
        },
    },
    task_collapse: Face {
        rim: Color::rgb(0xCA, 0xD8, 0xE7),
        inner: Color::rgb(0xDA, 0xE8, 0xF7),
        halo: Some((Color::rgb(0xA9, 0xB6, 0xC5), 64)),
        mark: Some(Color::rgb(0x2E, 0x48, 0x63)),
        ..Face::BLANK
    },
    task_collapse_hot: Face {
        rim: Color::rgb(0xCA, 0xD8, 0xE7),
        inner: Color::rgb(0xDA, 0xE8, 0xF7),
        halo: Some((Color::rgb(0xA9, 0xB6, 0xC5), 64)),
        mark: Some(Color::rgb(0xAC, 0xBA, 0xC8)),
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
        rim: [Color::rgb(0x41, 0x51, 0x62), Color::rgb(0x9A, 0xAD, 0xC0)],
        rim_axis: DIAGONAL,
        shading: Shading::Lit,
        chevron: OUTLINED,
        states: [
            lit(
                [
                    Color::rgb(0x9B, 0xAD, 0xC1),
                    Color::rgb(0x73, 0x85, 0x97),
                    Color::rgb(0x6C, 0x7D, 0x90),
                ],
                Color::rgb(0x9E, 0xB0, 0xC4),
                Color::rgb(0x67, 0x79, 0x8B),
            ),
            lit(
                [
                    Color::rgb(0x9E, 0xB0, 0xC4),
                    Color::rgb(0x82, 0x94, 0xA7),
                    Color::rgb(0x7A, 0x8C, 0x9E),
                ],
                Color::rgb(0x9E, 0xB0, 0xC4),
                Color::rgb(0x67, 0x79, 0x8B),
            ),
            lit(
                [
                    Color::rgb(0x91, 0xA3, 0xB6),
                    Color::rgb(0x6B, 0x7D, 0x8F),
                    Color::rgb(0x62, 0x73, 0x85),
                ],
                Color::rgb(0x9B, 0xAE, 0xC1),
                Color::rgb(0x5C, 0x6D, 0x7F),
            ),
        ],
    },
    start_menu: StartMenu {
        band: stops![0.0: 0xA8B8C9, 0.08: 0x92A4B7, 0.5: 0x7F91A4, 0.92: 0x6C7E92, 1.0: 0x56677A],
        edge: Color::rgb(0x67, 0x78, 0x8A),
        accent: Color::rgb(0xE6, 0xA2, 0x4E),
        band_ink: Color::rgb(0xFF, 0xFF, 0xFF),
        band_shadow: Color::rgb(0x34, 0x42, 0x4F),
        places: Color::rgb(0xE6, 0xEC, 0xF2),
        places_edge: Color::rgb(0xB6, 0xC4, 0xD3),
        places_ink: Color::rgb(0x22, 0x38, 0x4E),
        rule: Color::rgb(0xD7, 0xDC, 0xE1),
    },
    welcome_band: Color::rgb(0x30, 0x3D, 0x4A),
    welcome_field: Color::rgb(0x57, 0x66, 0x77),
    welcome_glow: Color::rgb(0x5F, 0x77, 0x93),
    welcome_rule: Color::rgb(0xD8, 0xE2, 0xEC),
    welcome_text: Color::rgb(0xFF, 0xFF, 0xFF),
    welcome_tile_hot: Color::rgb(0x63, 0x77, 0x8E),
    welcome_tile_frame: Color::rgb(0xF4, 0xF6, 0xF9),
};
