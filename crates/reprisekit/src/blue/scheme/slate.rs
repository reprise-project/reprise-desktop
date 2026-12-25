use super::*;
use crate::theme::Color;

pub const SLATE: Scheme = Scheme {
    name: "slate",
    system: System {
        active_title: Color::rgb(0x30, 0x79, 0xB3),
        gradient_active_title: Color::rgb(0x70, 0xB1, 0xEB),
        inactive_title: Color::rgb(0x6F, 0xA1, 0xD9),
        gradient_inactive_title: Color::rgb(0x83, 0xB7, 0xE3),
        title_text: Color::rgb(0xFF, 0xFF, 0xFF),
        inactive_title_text: Color::rgb(0xFF, 0xFF, 0xFF),
        button_face: Color::rgb(0xEB, 0xE9, 0xED),
        button_hilight: Color::rgb(0xFF, 0xFF, 0xFF),
        button_light: Color::rgb(0xDC, 0xDF, 0xE4),
        button_shadow: Color::rgb(0xB5, 0xB4, 0xB8),
        button_dk_shadow: Color::rgb(0x85, 0x87, 0x8C),
        button_text: Color::rgb(0x00, 0x00, 0x00),
        background: Color::rgb(0x00, 0x00, 0x40),
        window: Color::rgb(0xFF, 0xFF, 0xFF),
        window_frame: Color::rgb(0x00, 0x00, 0x00),
        window_text: Color::rgb(0x00, 0x00, 0x00),
        hilight: Color::rgb(0x30, 0x79, 0xB3),
        hilight_text: Color::rgb(0xFF, 0xFF, 0xFF),
        gray_text: Color::rgb(0xB5, 0xB4, 0xB8),
        menu: Color::rgb(0xFF, 0xFF, 0xFF),
        menu_text: Color::rgb(0x00, 0x00, 0x00),
        desktop_text: Color::rgb(0xFF, 0xFF, 0xFF),
        info_bk: Color::rgb(0xFF, 0xFF, 0xE1),
        info_text: Color::rgb(0x00, 0x00, 0x00),
        menu_hilight: Color::rgb(0x30, 0x79, 0xB3),
        menu_bar: Color::rgb(0xEB, 0xE9, 0xED),
        hot_light: Color::rgb(0x00, 0x00, 0x80),
        menu_band: Color::rgb(0x1E, 0x5A, 0x9E),
        gradient_menu_band: Color::rgb(0x3E, 0x9D, 0xE8),
        menu_band_top: Color::rgb(0x0D, 0x2A, 0x4A),
    },
    inks: Inks {
        title: Color::rgb(0xFF, 0xFF, 0xFF),
        title_inactive: Color::rgb(0xFF, 0xFF, 0xFF),
        title_shadow: Color::rgb(0x0A, 0x18, 0x83),
        start_label: Color::rgb(0xFF, 0xFF, 0xFF),
        start_shadow: Color::rgb(0x45, 0x4D, 0x11),
        bar_text: Color::rgb(0xFF, 0xFF, 0xFF),
        task_normal: Color::rgb(0xFF, 0xFF, 0xFF),
        task_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_checked: Color::rgb(0xFF, 0xFF, 0xFF),
        task_checked_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_pressed: Color::rgb(0xFF, 0xFF, 0xFF),
        greyed_label: Color::rgb(0xB5, 0xB4, 0xB8),
        group_label: Color::rgb(0x3E, 0x9D, 0xE8),
        calendar_letters: Color::rgb(0x0B, 0x2A, 0x5C),
        toolbar_pressed: Color::rgb(0x00, 0x00, 0x00),
        toolbar_disabled: Color::rgb(0xB5, 0xB4, 0xB8),
        toolbar_drop_disabled: Color::rgb(0xC9, 0xC9, 0xC2),
        rebar_label: Color::rgb(0x00, 0x00, 0x00),
        task_title: Color::rgb(0xC7, 0xE8, 0xFF),
        task_title_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_link: Color::rgb(0x00, 0x44, 0x75),
        task_link_hot: Color::rgb(0x00, 0x61, 0xAB),
        track_tick: Color::rgb(0xA1, 0xA1, 0x92),
        workspace: Color::rgb(0xB5, 0xB4, 0xB8),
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
        title_px: 11,
        bottom_corner: 5,
        taskbar_height: 30,
        start_left: 10,
        start_middle: 67,
        start_right: 22,
        task_height: 25,
        task_left: 13,
        task_right: 12,
        tray_edge: 3,
        dialog_drop: DialogDrop { left: 2, right: 1, bottom: 1, caption: 11 },
        radii: Radii { caption: 7.5, tab_item: 3.0, task_group_header: 0.0 },
    },
    caption: FrameFaces {
        normal: Face {
            rim: Color::rgb(0x01, 0x2F, 0x54),
            inner: Color::rgb(0x4D, 0x94, 0xCC),
            down: stops![0.0167: 0x012F54, 0.05: 0x4D94CC, 0.0833: 0x377EB6, 0.4833: 0x1C639B,
                0.5167: 0x054C84, 0.95: 0x01345D, 0.9833: 0x01223D],
            across: stops![0.0075: 0x012F54, 0.0224: 0x4D94CC, 0.0373: 0x044B83, 0.9627: 0x044B83,
                0.9776: 0x4D94CC, 0.9925: 0x012F54],
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x01, 0x2F, 0x54),
            inner: Color::rgb(0x1D, 0x64, 0x9C),
            down: stops![0.0167: 0x012F54, 0.05: 0x1D649C, 0.0833: 0x013158, 0.4167: 0x013A68,
                0.4833: 0x014880, 0.65: 0x0D548C, 0.95: 0x145B93, 0.9833: 0x014880],
            across: stops![0.0075: 0x012F54, 0.0224: 0x1D649C, 0.0373: 0x095088, 0.0821: 0x024981,
                0.9179: 0x024981, 0.9627: 0x095088, 0.9776: 0x1D649C, 0.9925: 0x012F54],
            ..Face::BLANK
        },
    },
    max_caption: FrameFaces {
        normal: Face {
            down: stops![0.0192: 0x012F54, 0.0577: 0x4D94CC, 0.0962: 0x377EB6, 0.3269: 0x2B72AA,
                0.3654: 0x1E659D, 0.4038: 0x1C639B, 0.4423: 0x054C84, 0.9423: 0x01345D,
                0.9808: 0x01223D],
            across: stops![0.0075: 0x024880],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.0192: 0x012F54, 0.0577: 0x1D649C, 0.0962: 0x013158, 0.3269: 0x013762,
                0.4038: 0x014880, 0.5962: 0x0D548C, 0.9423: 0x145B93, 0.9808: 0x01223D],
            across: stops![0.0075: 0x074E86],
            ..Face::BLANK
        },
    },
    frame_left: FrameFaces {
        normal: Face {
            across: stops![ramps::FRAME_LEFT_NORMAL_ACROSS; 0x01223D, 0x4D94CC, 0x01345D, 0x01345D],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0x01223D, 0.375: 0x1D649C, 0.875: 0x145B93],
            ..Face::BLANK
        },
    },
    frame_right: FrameFaces {
        normal: Face {
            across: stops![0.125: 0x01223D, 0.375: 0x01345D, 0.625: 0x4D94CC, 0.875: 0x01223D],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0x014880, 0.625: 0x1D649C, 0.875: 0x01223D],
            ..Face::BLANK
        },
    },
    frame_bottom: FrameFaces {
        normal: Face {
            down: stops![0.125: 0x01223D, 0.375: 0x01345D, 0.625: 0x4D94CC, 0.875: 0x01223D],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.125: 0x014880, 0.625: 0x1D649C, 0.875: 0x012F54],
            ..Face::BLANK
        },
    },
    min_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x0B, 0x52, 0x8A),
            down: stops![0.0238: 0x0B528A, 0.0714: 0x3E85BD, 0.119: 0x3178B0, 0.4048: 0x2269A1,
                0.5476: 0x074E86, 0.6429: 0x074E86, 0.8333: 0x175E96, 0.9286: 0x458CC4,
                0.9762: 0x012B4D],
            across: stops![0.0238: 0x014174, 0.0714: 0x2A71A9, 0.119: 0x175E96, 0.2143: 0x175E96,
                0.2619: 0x236AA2, 0.5476: 0x236AA2, 0.5952: 0x175E96, 0.881: 0x175E96,
                0.9286: 0x2A71A9, 0.9762: 0x014174],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x0B, 0x52, 0x8A),
            down: stops![0.0238: 0x0C538B, 0.0714: 0x539AD2, 0.119: 0x357CB4, 0.4048: 0x4087BF,
                0.4524: 0x3980B8, 0.5952: 0x3A81B9, 0.6429: 0x276EA6, 0.7381: 0x2F76AE,
                0.7857: 0x488FC7, 0.881: 0x589FD7, 0.9286: 0x75BCF4, 0.9762: 0x0F568E],
            across: stops![0.0238: 0x01447A, 0.0714: 0x478EC6, 0.119: 0x266DA5, 0.5: 0x4D94CC,
                0.881: 0x266DA5, 0.9286: 0x478EC6, 0.9762: 0x01447A],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x01, 0x10, 0x1D),
            down: stops![0.0238: 0x010102, 0.0714: 0x095088, 0.119: 0x013C6B, 0.1667: 0x013A68,
                0.3095: 0x013F71, 0.4048: 0x014880, 0.4524: 0x013F71, 0.5952: 0x014174,
                0.6429: 0x012E52, 0.7381: 0x01355F, 0.7857: 0x054C84, 0.8333: 0x054C84,
                0.9286: 0x2F76AE, 0.9762: 0x011E36],
            across: stops![0.0238: 0x01101D, 0.0714: 0x074E86, 0.119: 0x012C4F, 0.2619: 0x013967,
                0.3571: 0x024981, 0.5: 0x0D548C, 0.6429: 0x034A82, 0.7381: 0x013966,
                0.881: 0x012C4F, 0.9286: 0x074E86, 0.9762: 0x01080E],
            mark: Some(Color::rgb(0xBA, 0xBB, 0xBC)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x01, 0x2F, 0x54),
            down: stops![0.0238: 0x012F54, 0.0714: 0x034A82, 0.119: 0x014174, 0.2619: 0x014378,
                0.4048: 0x0A5189, 0.8333: 0x1A6199, 0.9286: 0x246BA3, 0.9762: 0x012F54],
            across: stops![0.0238: 0x012F54, 0.0714: 0x125991, 0.2619: 0x074E86, 0.881: 0x0C538B,
                0.9286: 0x125991, 0.9762: 0x012F54],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    close_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x0B, 0x52, 0x8A),
            down: stops![0.0238: 0x0B528A, 0.0714: 0xF08D77, 0.119: 0xD9806D, 0.2619: 0xE47459,
                0.4048: 0xE46848, 0.4524: 0xE03719, 0.5952: 0xDB3918, 0.6905: 0xE74B25,
                0.881: 0xEC8F75, 0.9286: 0xF6AE9B, 0.9762: 0x012B4D],
            across: stops![0.0238: 0x014174, 0.0714: 0xF06A66, 0.119: 0xDF6952, 0.1667: 0xE46A4F,
                0.2619: 0xE06A4F, 0.3095: 0xDE7060, 0.4048: 0xE47463, 0.5: 0xE47157,
                0.5952: 0xE47463, 0.6905: 0xDE7060, 0.7381: 0xE06A4F, 0.8333: 0xE46A4F,
                0.881: 0xDF6952, 0.9286: 0xF06A66, 0.9762: 0x014174],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x0B, 0x52, 0x8A),
            down: stops![0.0238: 0x0B528A, 0.0714: 0xF5AC99, 0.119: 0xE67C63, 0.2619: 0xF56F50,
                0.4048: 0xF86540, 0.4524: 0xF93200, 0.5952: 0xF63A00, 0.6429: 0xFF4106,
                0.6905: 0xFF4E1F, 0.7381: 0xFF7040, 0.7857: 0xFF8055, 0.881: 0xFC9C84,
                0.9286: 0xFBCFC2, 0.9762: 0x013E6F],
            across: stops![0.0238: 0x014378, 0.0714: 0xF59388, 0.119: 0xF26648, 0.1667: 0xF86348,
                0.2619: 0xF86853, 0.3095: 0xF7735E, 0.4048: 0xF77663, 0.6905: 0xF7735E,
                0.7857: 0xF8654A, 0.881: 0xF26648, 0.9286: 0xF59388, 0.9762: 0x014378],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x0B, 0x52, 0x8A),
            down: stops![0.0238: 0x0B528A, 0.0714: 0x97584B, 0.119: 0x802D21, 0.1667: 0x893526,
                0.2619: 0x972F1E, 0.4048: 0x992A16, 0.4524: 0x9B1002, 0.5952: 0x981502,
                0.6429: 0xA01903, 0.7381: 0xA03016, 0.881: 0x9E4D3D, 0.9286: 0x9E756D,
                0.9762: 0x013E6F],
            across: stops![0.0238: 0x014378, 0.0714: 0x975043, 0.119: 0x8B2514, 0.1667: 0x992B1A,
                0.3095: 0x993521, 0.6905: 0x993521, 0.8333: 0x992B1A, 0.881: 0x8B2514,
                0.9286: 0x975043, 0.9762: 0x014378],
            mark: Some(Color::rgb(0xDD, 0x98, 0x87)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x01, 0x2F, 0x54),
            down: stops![0.0238: 0x012F54, 0.0714: 0x034A82, 0.119: 0x014174, 0.2619: 0x014378,
                0.4048: 0x0A5189, 0.8333: 0x1A6199, 0.9286: 0x246BA3, 0.9762: 0x012F54],
            across: stops![0.0238: 0x012F54, 0.0714: 0x125991, 0.3571: 0x0C538B, 0.4048: 0x034A82,
                0.5952: 0x034A82, 0.6429: 0x0C538B, 0.9286: 0x125991, 0.9762: 0x012F54],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    taskbar: RestFaces {
        normal: Face {
            down: stops![0.0167: 0x012F54, 0.05: 0x4D94CC, 0.0833: 0x377EB6, 0.4833: 0x1C639B,
                0.5167: 0x054C84, 0.95: 0x01345D, 0.9833: 0x01223D],
            ..Face::BLANK
        },
    },
    start_button: LitFaces {
        normal: Face {
            rim: Color::rgb(0x13, 0x3D, 0x66),
            inner: Color::rgb(0xB0, 0xBC, 0xC8),
            down: stops![0.0167: 0x133D66, 0.05: 0xB0BCC8, 0.0833: 0x719FC8, 0.1167: 0x467BAA,
                0.3167: 0x2C5D89, 0.5167: 0x24537E, 0.55: 0x0D345C, 0.9833: 0x1E4B76],
            across: stops![0.0051: 0x1D4A74, 0.1061: 0x214F7A, 0.7828: 0x214F7A, 0.9343: 0x1B4771,
                0.9444: 0x23527D, 0.9545: 0x244D72, 0.9747: 0x275682, 0.9949: 0x48749A],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x13, 0x3D, 0x66),
            down: stops![0.0167: 0x133D66, 0.05: 0xB0BCC8, 0.0833: 0x719FC8, 0.1167: 0x487DAD,
                0.1833: 0x467BAA, 0.3167: 0x336593, 0.5167: 0x386B98, 0.55: 0x22507B,
                0.8167: 0x2D5E8B, 0.9833: 0x275682],
            across: stops![0.0051: 0x1E4B76, 0.0455: 0x1F4C77, 0.096: 0x295985, 0.1061: 0x30618F,
                0.7727: 0x30618F, 0.8838: 0x2A5A86, 0.9343: 0x1F4C76, 0.9444: 0x265581,
                0.9545: 0x265076, 0.9747: 0x285783, 0.9949: 0x47769C],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x05, 0x2A, 0x50),
            down: stops![0.0167: 0x03264B, 0.05: 0x24537E, 0.2167: 0x0E365E, 0.4833: 0x052A50,
                0.5167: 0x001B3A, 0.7833: 0x001836, 0.9833: 0x052A50],
            across: stops![0.0051: 0x05294F, 0.9646: 0x052A50, 0.9848: 0x0A3157, 0.9949: 0x427399],
            ..Face::BLANK
        },
    },
    task_button: TaskButtonFaces {
        normal: Face {
            down: stops![0.02: 0x347BB3, 0.06: 0x276EA6, 0.1: 0x458CC4, 0.22: 0x357CB4,
                0.46: 0x2A71A9, 0.54: 0x145B93, 0.62: 0x0C538B, 0.9: 0x014276, 0.94: 0x012F54,
                0.98: 0x010E19],
            across: stops![0.0192: 0x054C84, 0.0577: 0x084F87, 0.0962: 0x246BA3, 0.9038: 0x246BA3,
                0.9423: 0x084F87, 0.9808: 0x054C84],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.02: 0x347BB3, 0.06: 0x125991, 0.1: 0x2E75AD, 0.14: 0x2269A1,
                0.46: 0x0F568E, 0.5: 0x074E86, 0.54: 0x013E6F, 0.62: 0x013158, 0.86: 0x011C32,
                0.9: 0x011C32, 0.94: 0x010F1B, 0.98: 0x010F1B],
            across: stops![0.0192: 0x054C84, 0.0577: 0x013C6B, 0.0962: 0x074E86, 0.9038: 0x074E86,
                0.9423: 0x013C6B, 0.9808: 0x054C84],
            ..Face::BLANK
        },
        checked: Face {
            down: stops![0.02: 0x347BB3, 0.06: 0x010407, 0.1: 0x01335B, 0.14: 0x0C538B,
                0.22: 0x014880, 0.38: 0x013056, 0.46: 0x013056, 0.5: 0x012B4D, 0.54: 0x011729,
                0.58: 0x011B30, 0.86: 0x011627, 0.94: 0x012746, 0.98: 0x3A81B9],
            across: stops![0.0192: 0x054C84, 0.0577: 0x010910, 0.0962: 0x012542, 0.1346: 0x012B4D,
                0.8654: 0x012B4D, 0.9038: 0x012542, 0.9423: 0x010910, 0.9808: 0x054C84],
            ..Face::BLANK
        },
        checked_hot: Face {
            down: stops![0.02: 0x347BB3, 0.06: 0x01060B, 0.1: 0x125991, 0.14: 0x337AB2,
                0.5: 0x1E659D, 0.54: 0x0C538B, 0.86: 0x044B83, 0.94: 0x115890, 0.98: 0x66ADE5],
            across: stops![0.0192: 0x054C84, 0.0577: 0x010E19, 0.0962: 0x012E52, 0.1731: 0x013E6F,
                0.25: 0x01477F, 0.5192: 0x125991, 0.6731: 0x0B528A, 0.8269: 0x014276,
                0.9038: 0x013158, 0.9423: 0x011220, 0.9808: 0x054C84],
            ..Face::BLANK
        },
    },
    tray_area: RestFaces {
        normal: Face {
            down: stops![0.0167: 0x011220, 0.05: 0x276EA6, 0.0833: 0x10578F, 0.35: 0x00477F,
                0.4833: 0x01447A, 0.55: 0x013C6B, 0.5833: 0x012542, 0.9833: 0x011424],
            across: stops![0.125: 0x000000, 0.375: 0x013D6D, 0.875: 0x013D6D],
            ..Face::BLANK
        },
    },
    push_button: PushButtonFaces {
        normal: Face {
            down: stops![0.0217: 0xF0F0F0, 0.0652: 0x565656, 0.1087: 0xE0E0E0, 0.1522: 0xFCFCFC,
                0.2826: 0xFCFCFC, 0.5435: 0xEBEBEB, 0.587: 0xDDDDDD, 0.8478: 0xBABABA,
                0.8913: 0xAEAEAE, 0.9348: 0x575757, 0.9783: 0xF0F0F0],
            across: stops![0.0067: 0xF0F0F0, 0.02: 0x575757, 0.0333: 0xCFCFCF, 0.0467: 0xF4F4F4,
                0.9533: 0xF4F4F4, 0.9667: 0xCFCFCF, 0.98: 0x575757, 0.9933: 0xF0F0F0],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0217: 0xF0F0F0, 0.0652: 0x565656, 0.1087: 0xF5E8A1, 0.1522: 0xEFCF86,
                0.1957: 0xFDFDFD, 0.413: 0xF5F5F5, 0.5435: 0xEBEBEB, 0.587: 0xDDDDDD,
                0.8043: 0xBFBFBF, 0.8478: 0xF1B860, 0.8913: 0xDA7926, 0.9348: 0x575757,
                0.9783: 0xF0F0F0],
            across: stops![0.0067: 0xF0F0F0, 0.02: 0x575757, 0.0333: 0xEBBE73, 0.0467: 0xF1D78F,
                0.06: 0xF0F0F0, 0.94: 0xF0F0F0, 0.9533: 0xF1D78F, 0.9667: 0xEBBF73, 0.98: 0x575757,
                0.9933: 0xF0F0F0],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0217: 0xF0F0F0, 0.0652: 0x565656, 0.1087: 0xE0E0E0, 0.1522: 0x989898,
                0.1957: 0xBABABA, 0.4565: 0xDDDDDD, 0.5: 0xEBEBEB, 0.8043: 0xFDFDFD,
                0.8913: 0xFCFCFC, 0.9348: 0x575757, 0.9783: 0xF0F0F0],
            across: stops![0.0067: 0xF0F0F0, 0.02: 0x575757, 0.0333: 0x989898, 0.0467: 0xE4E4E4,
                0.9533: 0xE4E4E4, 0.9667: 0x989898, 0.98: 0x575757, 0.9933: 0xF0F0F0],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xF0, 0xF0, 0xF0),
            down: stops![0.0217: 0xF0F0F0, 0.0652: 0xC7C7C7, 0.1087: 0xFFFFFF, 0.8913: 0xFFFFFF,
                0.9348: 0xC7C7C7, 0.9783: 0xF0F0F0],
            across: stops![0.0067: 0xF0F0F0, 0.02: 0xC7C7C7, 0.0333: 0xFFFFFF, 0.9667: 0xFFFFFF,
                0.98: 0xC7C7C7, 0.9933: 0xF0F0F0],
            ..Face::BLANK
        },
        default: Face {
            down: stops![0.0217: 0xF0F0F0, 0.0652: 0x565656, 0.1087: 0xF5E8A1, 0.1522: 0xEFCF86,
                0.1957: 0xFDFDFD, 0.413: 0xF5F5F5, 0.5435: 0xEBEBEB, 0.587: 0xDDDDDD,
                0.8043: 0xBFBFBF, 0.8478: 0xF1B860, 0.8913: 0xDA7926, 0.9348: 0x575757,
                0.9783: 0xF0F0F0],
            across: stops![0.0067: 0xF0F0F0, 0.02: 0x575757, 0.0333: 0xEBBE73, 0.0467: 0xF1D78F,
                0.06: 0xF0F0F0, 0.94: 0xF0F0F0, 0.9533: 0xF1D78F, 0.9667: 0xEBBF73, 0.98: 0x575757,
                0.9933: 0xF0F0F0],
            ..Face::BLANK
        },
    },
    check_box: CheckBoxFaces {
        normal: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_NORMAL_DOWN; 0x1C5180, 0xE0E0DB, 0xF9F9F8, 0x1C5180],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_HOT_DOWN; 0x1C5180, 0xFDD684, 0xFCD380, 0xE7E7E3,
                0xE7E7E3, 0xF9BB4E, 0xF9B948, 0x1C5180],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_PRESSED_DOWN; 0x1C5180, 0xB7B7AD, 0xE6E5D6, 0x1C5180],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC6, 0xC5, 0xC9),
            down: stops![0.0385: 0xC6C5C9, 0.1154: 0xFFFFFF, 0.8846: 0xFFFFFF, 0.9615: 0xC6C5C9],
            ..Face::BLANK
        },
        normal_checked: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_NORMAL_CHECKED_DOWN; 0x1C5180, 0xE0E0DB, 0xF9F9F8,
                0x1C5180],
            mark: Some(Color::rgb(0x21, 0xA1, 0x21)),
            ..Face::BLANK
        },
        hot_checked: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_HOT_CHECKED_DOWN; 0x1C5180, 0xFDD684, 0xFCD380, 0xE7E7E3,
                0xE7E7E3, 0xF9BB4E, 0xF9B948, 0x1C5180],
            mark: Some(Color::rgb(0xFB, 0xCF, 0x78)),
            ..Face::BLANK
        },
        pressed_checked: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_PRESSED_CHECKED_DOWN; 0x1C5180, 0xB7B7AD, 0xE6E5D6,
                0x1C5180],
            mark: Some(Color::rgb(0x1C, 0x86, 0x1A)),
            ..Face::BLANK
        },
        disabled_checked: Face {
            rim: Color::rgb(0xC6, 0xC5, 0xC9),
            down: stops![0.0385: 0xC6C5C9, 0.1154: 0xFFFFFF, 0.8846: 0xFFFFFF, 0.9615: 0xC6C5C9],
            mark: Some(Color::rgb(0xC6, 0xC5, 0xC9)),
            ..Face::BLANK
        },
        normal_mixed: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_NORMAL_MIXED_DOWN; 0x1C5180, 0xE0E0DB, 0xF9F9F8,
                0x1C5180],
            mark: Some(Color::rgb(0x73, 0xC1, 0x72)),
            ..Face::BLANK
        },
        hot_mixed: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_HOT_MIXED_DOWN; 0x1C5180, 0xFDD684, 0xFCD380, 0xE7E7E3,
                0xE7E7E3, 0xF9BB4E, 0xF9B948, 0x1C5180],
            mark: Some(Color::rgb(0x21, 0xA1, 0x21)),
            ..Face::BLANK
        },
    },
    radio: RadioFaces {
        normal: Face {
            rim: Color::rgb(0x17, 0x4E, 0x7D),
            down: stops![ramps::RADIO_NORMAL_DOWN; 0x1E5381, 0x6889A6, 0xE0E0DB, 0xF5F5F4, 0x7091AF,
                0x1E5581],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x17, 0x4E, 0x7D),
            down: stops![0.0385: 0x1E5382, 0.1154: 0x708883, 0.1923: 0xFCD084, 0.2692: 0xF6D198,
                0.3462: 0xF9CB90, 0.4231: 0xF1C08C, 0.5: 0xF1EBD4, 0.5769: 0xF1BB82,
                0.6538: 0xF8C274, 0.7308: 0xF3C577, 0.8077: 0xF9B94E, 0.8846: 0x6F7A66,
                0.9615: 0x1E5581],
            mark: Some(Color::rgb(0xF1, 0xEF, 0xDF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x17, 0x4E, 0x7D),
            down: stops![ramps::RADIO_PRESSED_DOWN; 0x1E5382, 0x5C7D96, 0xB7B7B1, 0xD2D1C5,
                0xDFDDCF, 0x6B8BA3, 0x1E5581],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC6, 0xC5, 0xC9),
            down: stops![ramps::RADIO_DISABLED_DOWN; 0xC6C5C9],
            ..Face::BLANK
        },
        normal_checked: Face {
            rim: Color::rgb(0x17, 0x4E, 0x7D),
            down: stops![ramps::RADIO_NORMAL_CHECKED_DOWN; 0x1E5381, 0x6889A6, 0xE0E0DB, 0xF5F5F4,
                0x7091AF, 0x1E5581],
            mark: Some(Color::rgb(0x4D, 0xC3, 0x4A)),
            ..Face::BLANK
        },
        hot_checked: Face {
            rim: Color::rgb(0x17, 0x4E, 0x7D),
            down: stops![0.0385: 0x1E5382, 0.1154: 0x708883, 0.1923: 0xFCD084, 0.2692: 0xF6D198,
                0.3462: 0xF2DF9C, 0.4231: 0xF1D99C, 0.5: 0xF1EBD4, 0.5769: 0xF1D797,
                0.7308: 0xF5C271, 0.8077: 0xF9B94E, 0.8846: 0x6F7A66, 0.9615: 0x1E5581],
            mark: Some(Color::rgb(0x4D, 0xC2, 0x48)),
            ..Face::BLANK
        },
        pressed_checked: Face {
            rim: Color::rgb(0x17, 0x4E, 0x7D),
            down: stops![ramps::RADIO_PRESSED_CHECKED_DOWN; 0x1E5382, 0x5C7D96, 0xB7B7B1, 0xD2D1C5,
                0xDFDDCF, 0x6B8BA3, 0x1E5581],
            mark: Some(Color::rgb(0x49, 0xBB, 0x45)),
            ..Face::BLANK
        },
        disabled_checked: Face {
            rim: Color::rgb(0xC6, 0xC5, 0xC9),
            down: stops![ramps::RADIO_DISABLED_CHECKED_DOWN; 0xC6C5C9],
            mark: Some(Color::rgb(0xC6, 0xC5, 0xC9)),
            ..Face::BLANK
        },
    },
    group_box: Face { rim: Color::rgb(0xD6, 0xD5, 0xD9), ..Face::BLANK },
    scroll_arrow_up: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xBBBBBB, 0.0882: 0xFFFFFF, 0.1471: 0xFFFFFF, 0.5588: 0xD3D3D3,
                0.8529: 0xD2D2D2, 0.9118: 0xE0E0E0, 0.9706: 0xA4A4A4],
            across: stops![0.0294: 0xF0F0F0, 0.0882: 0x9B9B9B, 0.1471: 0xFFFFFF, 0.9118: 0xFFFFFF,
                0.9706: 0x9B9B9B],
            mark: Some(Color::rgb(0x5B, 0x64, 0x73)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0x686868, 0.0882: 0xFFFFFF, 0.3824: 0xFCFCFC, 0.6176: 0xD9D9D9,
                0.8529: 0xD7D7D7, 0.9118: 0xE0E0E0, 0.9706: 0x686868],
            across: stops![0.0294: 0xF0F0F0, 0.0882: 0x686868, 0.1471: 0xFFFFFF, 0.9118: 0xFFFFFF,
                0.9706: 0x686868],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0x686868, 0.0882: 0xF8F8F8, 0.1471: 0xC9C9C9, 0.3824: 0xFFFFFF,
                0.8529: 0xFFFFFF, 0.9706: 0x686868],
            across: stops![0.0294: 0xF0F0F0, 0.0882: 0x686868, 0.1471: 0xFFFFFF, 0.2059: 0xD9D9D9,
                0.8529: 0xD9D9D9, 0.9118: 0xFFFFFF, 0.9706: 0x686868],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xF0, 0xF0, 0xF0),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0294: 0xFFFFFF, 0.0882: 0xF3F3F3, 0.1471: 0xF8F8F8, 0.8529: 0xE9E9E9,
                0.9118: 0xFFFFFF, 0.9706: 0xCFCFCF],
            across: stops![0.0294: 0xF0F0F0, 0.0882: 0xFFFFFF, 0.1471: 0xF0F0F0, 0.2059: 0xF7F7F7,
                0.8529: 0xEAEAEA, 0.9118: 0xFFFFFF, 0.9706: 0xDBDBDB],
            mark: Some(Color::rgb(0xB7, 0xCB, 0xE3)),
            ..Face::BLANK
        },
    },
    scroll_arrow_left: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xF0F0F0, 0.0882: 0xBABABA, 0.1471: 0xFFFFFF, 0.2647: 0xFDFDFD,
                0.6176: 0xD3D3D3, 0.8529: 0xD2D2D2, 0.9118: 0xE0E0E0, 0.9706: 0xA4A4A4],
            across: stops![0.0294: 0x9B9B9B, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x9B9B9B],
            mark: Some(Color::rgb(0x5B, 0x64, 0x73)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xF0F0F0, 0.0882: 0x686868, 0.1471: 0xFFFFFF, 0.4412: 0xFCFCFC,
                0.6765: 0xD9D9D9, 0.8529: 0xD7D7D7, 0.9118: 0xE0E0E0, 0.9706: 0x686868],
            across: stops![0.0294: 0x686868, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x686868],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xF0F0F0, 0.0882: 0x686868, 0.1471: 0xF8F8F8, 0.2059: 0xC9C9C9,
                0.4412: 0xFDFDFD, 0.8529: 0xFFFFFF, 0.9706: 0x686868],
            across: stops![0.0294: 0x686868, 0.0882: 0xFFFFFF, 0.1471: 0xC9C9C9, 0.8529: 0xC9C9C9,
                0.9118: 0xFFFFFF, 0.9706: 0x686868],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xF0, 0xF0, 0xF0),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0294: 0xF0F0F0, 0.0882: 0xFFFFFF, 0.1471: 0xF0F0F0, 0.2059: 0xF7F7F7,
                0.8529: 0xEAEAEA, 0.9118: 0xFFFFFF, 0.9706: 0xCCCCCC],
            across: stops![0.0294: 0xFFFFFF, 0.0882: 0xF3F3F3, 0.1471: 0xF8F8F8, 0.8529: 0xEAEAEA,
                0.9118: 0xFFFFFF, 0.9706: 0xE3E3E3],
            mark: Some(Color::rgb(0xB7, 0xCB, 0xE3)),
            ..Face::BLANK
        },
    },
    scroll_thumb_v: LitGreyedFaces {
        normal: Face {
            down: stops![0.0227: 0xBDBDBD, 0.0682: 0xFFFFFF, 0.1136: 0xEEEEEE, 0.8864: 0xEDEDED,
                0.9318: 0xD7D7D7, 0.9773: 0xA4A4A4],
            across: stops![0.0294: 0xF0F0F0, 0.0882: 0x9B9B9B, 0.1471: 0xFFFFFF, 0.2647: 0xF0F0F0,
                0.4412: 0xEDEDED, 0.7941: 0xD3D3D3, 0.8529: 0xD4D4D4, 0.9118: 0xFFFFFF,
                0.9706: 0x9B9B9B],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0227: 0x686868, 0.0682: 0xFFFFFF, 0.1136: 0xF0F0F0, 0.8864: 0xF1F1F1,
                0.9318: 0xDADADA, 0.9773: 0x686868],
            across: stops![0.0294: 0xF1F1F1, 0.0882: 0x686868, 0.1471: 0xFFFFFF, 0.4412: 0xF0F0F0,
                0.7941: 0xD1D1D1, 0.8529: 0xD3D3D3, 0.9118: 0xFFFFFF, 0.9706: 0x686868],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0227: 0x4C4C4C, 0.0682: 0xFFFFFF, 0.1136: 0xDADADA, 0.8864: 0xDADADA,
                0.9318: 0xB6B6B6, 0.9773: 0x4C4C4C],
            across: stops![0.0294: 0xF0F0F0, 0.0882: 0x4C4C4C, 0.1471: 0xFFFFFF, 0.2059: 0xCDCDCD,
                0.4412: 0xDADADA, 0.5588: 0xEFEFEF, 0.9118: 0xFFFFFF, 0.9706: 0x4C4C4C],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xEF, 0xEF, 0xEF),
            down: stops![0.0227: 0xFFFFFF, 0.0682: 0xECECEC, 0.1136: 0xF4F4F4, 0.8409: 0xF1F1F1,
                0.8864: 0xE8E8E8, 0.9318: 0xFFFFFF, 0.9773: 0xC3C3C3],
            across: stops![0.0294: 0xEFEFEF, 0.0882: 0xFFFFFF, 0.1471: 0xE9E9E9, 0.2059: 0xF2F2F2,
                0.3235: 0xF2F2F2, 0.8529: 0xE8E8E8, 0.9118: 0xFFFFFF, 0.9706: 0xCCCCCC],
            ..Face::BLANK
        },
    },
    scroll_thumb_h: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xEFEFEF, 0.0882: 0xBDBDBD, 0.1471: 0xFFFFFF, 0.2647: 0xF0F0F0,
                0.4412: 0xEDEDED, 0.9118: 0xCECECE, 0.9706: 0xA4A4A4],
            across: stops![0.0227: 0x9B9B9B, 0.0682: 0xFFFFFF, 0.1136: 0xEEEEEE, 0.1591: 0xEDEDED,
                0.8864: 0xEDEDED, 0.9318: 0xFFFFFF, 0.9773: 0x9B9B9B],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xEFEFEF, 0.0882: 0x686868, 0.1471: 0xFFFFFF, 0.9118: 0xCBCBCB,
                0.9706: 0x686868],
            across: stops![0.0227: 0x686868, 0.0682: 0xFFFFFF, 0.1136: 0xF1F1F1, 0.1591: 0xF0F0F0,
                0.8864: 0xF0F0F0, 0.9318: 0xFFFFFF, 0.9773: 0x686868],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xEFEFEF, 0.0882: 0x4C4C4C, 0.1471: 0xF8F8F8, 0.2059: 0xCDCDCD,
                0.4412: 0xDADADA, 0.5588: 0xEFEFEF, 0.8529: 0xFFFFFF, 0.9118: 0xB6B6B6,
                0.9706: 0x4C4C4C],
            across: stops![0.0227: 0x4C4C4C, 0.0682: 0xFFFFFF, 0.1136: 0xDADADA, 0.8864: 0xDADADA,
                0.9318: 0xFFFFFF, 0.9773: 0x4C4C4C],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xEF, 0xEF, 0xEF),
            down: stops![0.0294: 0xEFEFEF, 0.0882: 0xFFFFFF, 0.1471: 0xE9E9E9, 0.2059: 0xF2F2F2,
                0.3235: 0xF2F2F2, 0.8529: 0xE8E8E8, 0.9118: 0xFFFFFF, 0.9706: 0xCCCCCC],
            across: stops![0.0227: 0xFFFFFF, 0.0682: 0xECECEC, 0.1136: 0xF4F4F4, 0.8409: 0xF1F1F1,
                0.8864: 0xE8E8E8, 0.9318: 0xFFFFFF, 0.9773: 0xC3C3C3],
            ..Face::BLANK
        },
    },
    scroll_grip_v: ScrollGripFaces {
        normal: Face { down: stops![0.0625: 0xFFFFFF, 0.1875: 0x999999], ..Face::BLANK },
        hot: Face { down: stops![0.0625: 0xFFFFFF, 0.1875: 0x999999], ..Face::BLANK },
        disabled: None,
    },
    scroll_track_v: ScrollTrackFaces {
        normal: Face {
            across: stops![0.0294: 0xEBEBEB, 0.7941: 0xFCFCFC, 0.9118: 0xFCFCFC, 0.9706: 0xEBEBEB],
            ..Face::BLANK
        },
        pressed: Face {
            across: stops![0.0294: 0xCACACA, 0.0882: 0xDCDCDC, 0.7941: 0xF8F8F8, 0.9118: 0xF8F8F8,
                0.9706: 0xCACACA],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xFC, 0xFC, 0xFC),
            across: stops![0.0294: 0xF0F0F0, 0.0882: 0xFCFCFC, 0.9118: 0xFCFCFC, 0.9706: 0xF0F0F0],
            ..Face::BLANK
        },
    },
    scroll_track_h: ScrollTrackFaces {
        normal: Face {
            rim: Color::rgb(0xFC, 0xFC, 0xFC),
            inner: Color::rgb(0xFC, 0xFC, 0xFC),
            halo: None,
            down: stops![0.0294: 0xEBEBEB, 0.7941: 0xFCFCFC, 0.9118: 0xFCFCFC, 0.9706: 0xEBEBEB],
            across: stops![ramps::SCROLL_TRACK_H_NORMAL_ACROSS; 0xFAFAFA],
            mark: None,
        },
        pressed: Face {
            rim: Color::rgb(0xF8, 0xF8, 0xF8),
            inner: Color::rgb(0xF8, 0xF8, 0xF8),
            halo: None,
            down: stops![0.0294: 0xCACACA, 0.0882: 0xDCDCDC, 0.7941: 0xF8F8F8, 0.9118: 0xF8F8F8,
                0.9706: 0xCACACA],
            across: stops![ramps::SCROLL_TRACK_H_PRESSED_ACROSS; 0xF4F4F4],
            mark: None,
        },
        disabled: Face {
            rim: Color::rgb(0xFC, 0xFC, 0xFC),
            inner: Color::rgb(0xFC, 0xFC, 0xFC),
            halo: None,
            down: stops![0.0294: 0xEBEBEB, 0.7941: 0xFCFCFC, 0.9118: 0xFCFCFC, 0.9706: 0xEBEBEB],
            across: stops![ramps::SCROLL_TRACK_H_DISABLED_ACROSS; 0xFAFAFA],
            mark: None,
        },
    },
    edit_border: GreyedFaces {
        normal: Face { rim: Color::rgb(0xB5, 0xB4, 0xB8), ..Face::BLANK },
        disabled: Face {
            rim: Color::rgb(0xC9, 0xC7, 0xBA),
            inner: Color::rgb(0xF5, 0xF4, 0xEA),
            ..Face::BLANK
        },
    },
    list_border: None,
    combo_drop: LitGreyedFaces {
        normal: Face {
            down: stops![0.0263: 0xBABABA, 0.0789: 0xFBFBFB, 0.1842: 0xFDFDFD, 0.4474: 0xEDEDED,
                0.6053: 0xEDEDED, 0.7105: 0xD6D6D6, 0.9211: 0xBDBDBD, 0.9737: 0xA4A4A4],
            across: stops![0.0294: 0x9B9B9B, 0.0882: 0xFFFFFF, 0.1471: 0xD6D6D6, 0.8529: 0xD6D6D6,
                0.9118: 0xFFFFFF, 0.9706: 0x9B9B9B],
            mark: Some(Color::rgb(0x32, 0x32, 0x32)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0263: 0x686868, 0.0789: 0xF5E8A1, 0.1316: 0xEFCF86, 0.1842: 0xFAFAFA,
                0.6053: 0xF1F1F1, 0.8684: 0xC8C8C8, 0.9211: 0xF1B860, 0.9737: 0xDA7926],
            across: stops![0.0294: 0x686868, 0.0882: 0xE09141, 0.1471: 0xEBBF6D, 0.2059: 0xDFDFDF,
                0.7941: 0xDFDFDF, 0.8529: 0xEBBF6D, 0.9118: 0xE09141, 0.9706: 0x686868],
            mark: Some(Color::rgb(0x32, 0x32, 0x32)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0263: 0x4C4C4C, 0.0789: 0xF8F8F8, 0.1316: 0xC9C9C9, 0.3421: 0xFDFDFD,
                0.3947: 0xFFFFFF, 0.8684: 0xFFFFFF, 0.9211: 0xB6B6B6, 0.9737: 0x4C4C4C],
            across: stops![0.0294: 0x4C4C4C, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x4C4C4C],
            mark: Some(Color::rgb(0x32, 0x32, 0x32)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            inner: Color::rgb(0xC7, 0xC7, 0xC7),
            down: stops![0.0263: 0xFFFFFF, 0.0789: 0xC7C7C7, 0.1316: 0xFFFFFF, 0.8684: 0xFFFFFF,
                0.9211: 0xC7C7C7, 0.9737: 0xFFFFFF],
            across: stops![0.0294: 0xFFFFFF, 0.0882: 0xC7C7C7, 0.1471: 0xFFFFFF, 0.8529: 0xFFFFFF,
                0.9118: 0xC7C7C7, 0.9706: 0xFFFFFF],
            mark: Some(Color::rgb(0xC7, 0xC7, 0xC7)),
            ..Face::BLANK
        },
    },
    tab_item: TabItemFaces {
        normal: Face {
            rim: Color::rgb(0xA7, 0xA7, 0xA7),
            down: stops![0.0833: 0xFFFFFF, 0.3056: 0xFFFFFF, 0.5278: 0xF0F0F0, 0.5833: 0xF0F0F0,
                0.75: 0xE3E3E3, 0.9722: 0xC6C6C6],
            across: stops![0.0: 0xFFFFFF],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xA3, 0xA3, 0xA3),
            down: stops![0.0833: 0xFFC83C, 0.1666: 0xFFC73C, 0.1667: 0xFFFFFF, 0.3056: 0xFFFFFF,
                0.5278: 0xF4F4F4, 0.6389: 0xF3F3F3, 0.8056: 0xEBEBEB, 0.9722: 0xDCDCDC],
            across: stops![0.0: 0xFFFFFF],
            mark: Some(Color::rgb(0xE6, 0x8B, 0x2C)),
            ..Face::BLANK
        },
        checked: Face {
            rim: Color::rgb(0x9D, 0x9D, 0x9D),
            down: stops![ramps::TAB_ITEM_CHECKED_DOWN; 0xFFC83C, 0xFFC73C, 0xFDFDFD, 0xFDFDFD],
            across: stops![ramps::TAB_ITEM_CHECKED_ACROSS; 0xFFFFFF],
            mark: Some(Color::rgb(0xE6, 0x8B, 0x2C)),
            ..Face::BLANK
        },
    },
    tab_pane: RestFaces {
        normal: Face {
            rim: Color::rgb(0x9D, 0x9D, 0x9D),
            inner: Color::rgb(0xFD, 0xFD, 0xFD),
            down: stops![0.0: 0xFDFDFD, 1.0: 0xF7F7F7],
            across: stops![ramps::TAB_PANE_NORMAL_ACROSS; 0xC7C7C7, 0xE4E4E4],
            ..Face::BLANK
        },
    },
    progress_bar: Face {
        down: stops![ramps::PROGRESS_BAR_NORMAL_DOWN; 0x686868, 0xBEBEBE, 0xEFEFEF, 0xFFFFFF,
            0xFFFFFF, 0xEFEFEF, 0x686868],
        ..Face::BLANK
    },
    progress_chunk: Face {
        down: stops![0.0714: 0x16834E, 0.2143: 0x7CC383, 0.3571: 0x5EBF63, 0.5: 0x18D927,
            0.6429: 0x20E636, 0.7857: 0x15E81E, 0.9286: 0x16834E],
        ..Face::BLANK
    },
    trackbar_track: Face {
        down: stops![ramps::TRACKBAR_TRACK_NORMAL_DOWN; 0x9D9C99, 0xF2F1E9, 0xF0EDE0, 0xFFFFFF],
        ..Face::BLANK
    },
    trackbar_thumb: LitGreyedFaces {
        normal: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0238: 0xB5C4CD, 0.0714: 0x66CE65, 0.1667: 0x21B81F],
            across: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.3182: 0xF1F1F1,
                0.4091: 0xD4D4E0, 0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2,
                0.8636: 0xB7B6C4, 0.9545: 0x778892],
            mark: Some(Color::rgb(0x1A, 0x91, 0x18)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0238: 0xB5C4CD, 0.0714: 0xFBCB74, 0.1667: 0xF9B435],
            across: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.3182: 0xF1F1F1,
                0.4091: 0xD4D4E0, 0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2,
                0.8636: 0xB7B6C4, 0.9545: 0x778892],
            mark: Some(Color::rgb(0xC4, 0x8E, 0x2A)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0238: 0xB5C4CD, 0.0714: 0x66B65C, 0.1667: 0x229512],
            across: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.3182: 0xF1F1F1,
                0.4091: 0xD4D4E0, 0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2,
                0.8636: 0xB7B6C4, 0.9545: 0x778892],
            mark: Some(Color::rgb(0x1B, 0x75, 0x0E)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xD6, 0xD4, 0xC6),
            down: stops![0.0238: 0xD6D4C6, 0.119: 0xCECCC0, 0.1667: 0xF5F4EA],
            across: stops![ramps::TRACKBAR_THUMB_DISABLED_ACROSS; 0xD6D4C6, 0xF7F6EE, 0xF5F4EA,
                0xE3E2D9, 0xBFBCAD],
            ..Face::BLANK
        },
    },
    trackbar_track_v: Face {
        across: stops![ramps::TRACKBAR_TRACK_V_NORMAL_ACROSS; 0x989794, 0xECEBE4, 0xF3F2EA,
            0xFEFEFE],
        ..Face::BLANK
    },
    trackbar_thumb_v: LitFaces {
        normal: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.5: 0xD4D3E1,
                0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2, 0.8636: 0xB7B6C4,
                0.9545: 0x778892],
            across: stops![ramps::TRACKBAR_THUMB_V_NORMAL_ACROSS; 0xB5C4CD, 0x66D366, 0x48CB46,
                0xD4D3E0, 0xD4D3E0, 0x1FAE1D, 0x1C9A1A, 0x778892],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.5: 0xD4D3E1,
                0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2, 0.8636: 0xB7B6C4,
                0.9545: 0x778892],
            across: stops![ramps::TRACKBAR_THUMB_V_HOT_ACROSS; 0xB5C4CD, 0xFBCB74, 0xFAC158,
                0xD4D3E0, 0xD4D3E0, 0xE2A330, 0xC8912B, 0x778892],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.5: 0xD4D3E1,
                0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2, 0.8636: 0xB7B6C4,
                0.9545: 0x778892],
            across: stops![ramps::TRACKBAR_THUMB_V_PRESSED_ACROSS; 0xB5C4CD, 0x66B65C, 0x48A73B,
                0xD4D3E0, 0xD4D3E0, 0x1F8710, 0x1C7A0F, 0x778892],
            ..Face::BLANK
        },
    },
    spin_up: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0x969696, 0.1875: 0xFBFBFB, 0.3125: 0xFDFDFD, 0.4375: 0xD0D0D0,
                0.6875: 0xBDBDBD, 0.8125: 0x969696, 0.9375: 0xFFFFFF],
            across: stops![0.0333: 0x9B9B9B, 0.1: 0xDCDCDC, 0.1667: 0xFBFBFB, 0.8333: 0xFBFBFB,
                0.9: 0xDCDCDC, 0.9667: 0x9B9B9B],
            mark: Some(Color::rgb(0x01, 0x3F, 0x71)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0x686868, 0.1875: 0xF5E8A1, 0.3125: 0xEFCF86, 0.4375: 0xD6D6D6,
                0.5625: 0xF1B860, 0.6875: 0xDA7926, 0.8125: 0x686868, 0.9375: 0xFFFFFF],
            across: stops![0.0333: 0x686868, 0.1: 0xF1D78E, 0.1667: 0xF5E8A1, 0.8333: 0xF5E8A1,
                0.9: 0xF1D78E, 0.9667: 0x686868],
            mark: Some(Color::rgb(0x01, 0x3F, 0x71)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x4C4C4C, 0.1875: 0xF8F8F8, 0.3125: 0xC9C9C9, 0.4375: 0xFFFFFF,
                0.5625: 0xFFFFFF, 0.6875: 0xDBDBDB, 0.8125: 0x4C4C4C, 0.9375: 0xFFFFFF],
            across: stops![0.0333: 0x4C4C4C, 0.1: 0xDEDEDE, 0.1667: 0xF8F8F8, 0.8333: 0xF8F8F8,
                0.9: 0xDEDEDE, 0.9667: 0x4C4C4C],
            mark: Some(Color::rgb(0x01, 0x3F, 0x71)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC7, 0xC7, 0xC7),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0625: 0xC7C7C7, 0.1875: 0xFFFFFF, 0.6875: 0xFFFFFF, 0.8125: 0xC7C7C7,
                0.9375: 0xFFFFFF],
            across: stops![0.0333: 0xC7C7C7, 0.1: 0xFFFFFF, 0.9: 0xFFFFFF, 0.9667: 0xC7C7C7],
            mark: Some(Color::rgb(0xC7, 0xC7, 0xC7)),
            ..Face::BLANK
        },
    },
    spin_down: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0xFFFFFF, 0.1875: 0x969696, 0.3125: 0xFBFBFB, 0.4375: 0xFDFDFD,
                0.5625: 0xD0D0D0, 0.8125: 0xBDBDBD, 0.9375: 0x969696],
            across: stops![0.0333: 0x9B9B9B, 0.1: 0xE3E3E3, 0.1667: 0xBDBDBD, 0.8333: 0xBDBDBD,
                0.9: 0xE3E3E3, 0.9667: 0x9B9B9B],
            mark: Some(Color::rgb(0x01, 0x3F, 0x71)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0xFFFFFF, 0.1875: 0x686868, 0.3125: 0xF5E8A1, 0.4375: 0xEFCF86,
                0.5625: 0xD6D6D6, 0.6875: 0xF1B860, 0.8125: 0xDA7926, 0.9375: 0x686868],
            across: stops![0.0333: 0x686868, 0.1: 0xDA7926, 0.9: 0xDA7926, 0.9667: 0x686868],
            mark: Some(Color::rgb(0x01, 0x3F, 0x71)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0xFFFFFF, 0.1875: 0x4C4C4C, 0.3125: 0xF8F8F8, 0.4375: 0xC9C9C9,
                0.5625: 0xFFFFFF, 0.6875: 0xFFFFFF, 0.8125: 0xDBDBDB, 0.9375: 0x4C4C4C],
            across: stops![0.0333: 0x4C4C4C, 0.1: 0xCBCBCB, 0.1667: 0xDBDBDB, 0.8333: 0xDBDBDB,
                0.9: 0xCBCBCB, 0.9667: 0x4C4C4C],
            mark: Some(Color::rgb(0x01, 0x3F, 0x71)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC7, 0xC7, 0xC7),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0625: 0xFFFFFF, 0.1875: 0xC7C7C7, 0.3125: 0xFFFFFF, 0.8125: 0xFFFFFF,
                0.9375: 0xC7C7C7],
            across: stops![0.0333: 0xC7C7C7, 0.1: 0xFFFFFF, 0.9: 0xFFFFFF, 0.9667: 0xC7C7C7],
            mark: Some(Color::rgb(0xC7, 0xC7, 0xC7)),
            ..Face::BLANK
        },
    },
    help_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x0B, 0x52, 0x8A),
            down: stops![0.0238: 0x0B528A, 0.0714: 0x3E85BD, 0.119: 0x3178B0, 0.4048: 0x2269A1,
                0.5476: 0x074E86, 0.6429: 0x074E86, 0.8333: 0x175E96, 0.9286: 0x458CC4,
                0.9762: 0x012B4D],
            across: stops![0.0238: 0x014174, 0.0714: 0x2A71A9, 0.119: 0x175E96, 0.4048: 0x125991,
                0.4524: 0x236AA2, 0.5: 0x246BA3, 0.6429: 0x10578F, 0.881: 0x175E96,
                0.9286: 0x2A71A9, 0.9762: 0x014174],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x0B, 0x52, 0x8A),
            down: stops![0.0238: 0x0C538B, 0.0714: 0x539AD2, 0.119: 0x357CB4, 0.3095: 0x3077AF,
                0.4048: 0x3980B8, 0.5476: 0x2D74AC, 0.6429: 0x3279B1, 0.6905: 0x4087BF,
                0.7857: 0x3E85BD, 0.881: 0x589FD7, 0.9286: 0x75BCF4, 0.9762: 0x0F568E],
            across: stops![0.0238: 0x01447A, 0.0714: 0x478EC6, 0.119: 0x266DA5, 0.2619: 0x347BB3,
                0.4048: 0x4D94CB, 0.5952: 0x549BD3, 0.7381: 0x337AB2, 0.881: 0x266DA5,
                0.9286: 0x478EC6, 0.9762: 0x01447A],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x01, 0x10, 0x1D),
            down: stops![0.0238: 0x010102, 0.0714: 0x095088, 0.119: 0x013C6B, 0.2143: 0x01355F,
                0.3095: 0x013762, 0.4048: 0x013F71, 0.4524: 0x013762, 0.5952: 0x01355F,
                0.6429: 0x013864, 0.6905: 0x014880, 0.7381: 0x014174, 0.8333: 0x054C84,
                0.9286: 0x2F76AE, 0.9762: 0x011E36],
            across: stops![0.0238: 0x01101D, 0.0714: 0x074E86, 0.119: 0x012C4F, 0.2619: 0x013A68,
                0.3571: 0x064D85, 0.5: 0x0C538B, 0.5476: 0x155B91, 0.5952: 0x125991,
                0.6905: 0x014477, 0.7381: 0x013966, 0.881: 0x012C4F, 0.9286: 0x074E86,
                0.9762: 0x01080E],
            mark: Some(Color::rgb(0xBA, 0xBB, 0xBC)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x01, 0x2F, 0x54),
            down: stops![0.0238: 0x012F54, 0.0714: 0x034A82, 0.119: 0x014174, 0.2619: 0x014378,
                0.4048: 0x0A5189, 0.8333: 0x1A6199, 0.9286: 0x246BA3, 0.9762: 0x012F54],
            across: stops![0.0238: 0x012F54, 0.0714: 0x125991, 0.119: 0x0C538B, 0.4048: 0x12598F,
                0.5: 0x044B83, 0.5476: 0x16588F, 0.5952: 0x165D95, 0.7381: 0x0C538B,
                0.9286: 0x125991, 0.9762: 0x012F54],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    size_box: RestFaces {
        normal: Face {
            rim: Color::rgb(0xD6, 0xD5, 0xD9),
            inner: Color::rgb(0xD6, 0xD5, 0xD9),
            down: stops![ramps::SIZE_BOX_NORMAL_DOWN; 0xD6D5D9, 0xD6D5D9, 0xFFFFFF, 0xD6D5D9,
                0xD6D5D9, 0xFFFFFF, 0xD6D5D9, 0xD6D5D9, 0xFFFFFF],
            ..Face::BLANK
        },
    },
    toolbar_button: ToolbarFaces {
        hot: Face {
            rim: Color::rgb(0xCA, 0xCA, 0xCA),
            down: stops![0.0132: 0xCACACA, 0.0395: 0xFEFEFE, 0.2237: 0xF6F6F6, 0.8816: 0xF2F2F2,
                0.9079: 0xEEEEEE, 0.9868: 0xCACACA],
            across: stops![0.0556: 0xCACACA, 0.1667: 0xF6F6F6, 0.7222: 0xEFEFEF, 0.8333: 0xE7E7E7,
                0.9444: 0xCACACA],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x8D, 0x8D, 0x8D),
            down: stops![ramps::TOOLBAR_BUTTON_PRESSED_DOWN; 0x8D8D8D, 0xDBDBDB, 0xE7E7E7, 0xDFDFDF,
                0xECECEC, 0x8D8D8D],
            across: stops![0.0556: 0x8D8D8D, 0.1667: 0xDDDDDD, 0.7222: 0xE4E4E4, 0.8333: 0xE4E4E4,
                0.9444: 0x8D8D8D],
            ..Face::BLANK
        },
        checked: Face {
            rim: Color::rgb(0x81, 0x81, 0x81),
            down: stops![ramps::TOOLBAR_BUTTON_CHECKED_DOWN; 0x818181, 0xFFFFFF, 0xFFFFFF,
                0x818181],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_ACROSS; 0x818181, 0xFFFFFF, 0xFFFFFF,
                0x818181],
            ..Face::BLANK
        },
        checked_hot: Face {
            rim: Color::rgb(0x81, 0x81, 0x81),
            down: stops![0.0132: 0x818181, 0.0395: 0xFFFFFF, 0.9079: 0xFBFBFB, 0.9605: 0xE0E0E0,
                0.9868: 0x818181],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_HOT_ACROSS; 0x818181, 0xFEFEFE, 0xFDFDFD,
                0xF2F2F2, 0x818181],
            ..Face::BLANK
        },
    },
    toolbar_separator: RestFaces {
        normal: Face { rim: Color::rgb(0xD6, 0xD5, 0xD9), ..Face::BLANK },
    },
    rebar: RestFaces {
        normal: Face {
            rim: Color::rgb(0xC2, 0xC2, 0xC2),
            inner: Color::rgb(0xE4, 0xE4, 0xE4),
            down: stops![0.0385: 0xE3E3E3, 0.8846: 0xE3E3E3, 0.9615: 0xC2C2C2],
            across: stops![0.0016: 0xE5E5E5, 0.9984: 0xE0E0E0],
            ..Face::BLANK
        },
    },
    rebar_band: RestFaces {
        normal: Face {
            down: stops![ramps::REBAR_BAND_NORMAL_DOWN; 0xD6D5D9, 0xF5F5F5],
            ..Face::BLANK
        },
    },
    header_item: LitFaces {
        normal: Face {
            down: stops![0.025: 0xDBDBDB, 0.925: 0xDBDBDB, 0.975: 0xC2C2C2],
            across: stops![0.0278: 0xDBDBDB, 0.9167: 0xDBDBDB, 0.9722: 0xC2C2C2],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.025: 0xE6E6E6, 0.825: 0xE6E6E6, 0.875: 0xFAC746, 0.925: 0xF9B119,
                0.975: 0xC2C2C2],
            across: stops![0.0278: 0xE6E6E6, 0.9167: 0xE6E6E6, 0.9722: 0xC2C2C2],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB4, 0xB4, 0xB4),
            down: stops![0.025: 0xBEBEBE, 0.075: 0xD2D2D2, 0.125: 0xDBDBDB, 0.925: 0xDBDBDB,
                0.975: 0xB4B4B4],
            ..Face::BLANK
        },
    },
    header_filler: RestFaces {
        normal: Face {
            down: stops![0.025: 0xDBDBDB, 0.925: 0xDBDBDB, 0.975: 0xC2C2C2],
            ..Face::BLANK
        },
    },
    status_bar: RestFaces {
        normal: Face {
            down: stops![0.0217: 0xE0E0E0, 0.1087: 0xF4F4F4, 0.9783: 0xF4F4F4],
            across: stops![0.0074: 0xF4F4F4],
            ..Face::BLANK
        },
    },
    status_pane: RestFaces { normal: Face { across: stops![0.5: 0xD7D7D7], ..Face::BLANK } },
    task_pane: RestFaces {
        normal: Face {
            inner: Color::rgb(0x00, 0x5F, 0xA8),
            down: stops![ramps::TASK_PANE_NORMAL_DOWN; 0x0061AB, 0x004475],
            ..Face::BLANK
        },
    },
    task_group_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0x01, 0x2F, 0x54),
            down: stops![0.0217: 0x012F54, 0.0652: 0x4D94CC, 0.1087: 0x367DB5, 0.5: 0x1E659D,
                0.5435: 0x064D86, 0.587: 0x014881, 0.9783: 0x012F54],
            across: stops![0.0027: 0x1457A4, 0.0081: 0x064D86, 0.9919: 0x064D86, 0.9973: 0x1457A4],
            ..Face::BLANK
        },
    },
    task_group_body: RestFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            across: stops![ramps::TASK_GROUP_BODY_NORMAL_ACROSS; 0xFFFFFF, 0xEBEFF2, 0xFFFFFF],
            ..Face::BLANK
        },
    },
    task_collapse: Face {
        rim: Color::rgb(0x01, 0x2F, 0x54),
        inner: Color::rgb(0x4D, 0x94, 0xCC),
        mark: Some(Color::rgb(0xE2, 0xF2, 0xFF)),
        ..Face::BLANK
    },
    task_collapse_hot: Face {
        rim: Color::rgb(0x01, 0x2F, 0x54),
        inner: Color::rgb(0x4D, 0x94, 0xCC),
        mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
        ..Face::BLANK
    },
    explorer_bar_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0xB5, 0xB4, 0xB8),
            across: stops![ramps::EXPLORER_BAR_HEADER_NORMAL_ACROSS; 0xE5E5E5, 0xE0E0E0],
            ..Face::BLANK
        },
    },
    explorer_bar_close_hot: Face {
        rim: Color::rgb(0xCA, 0xCA, 0xCA),
        down: stops![0.0294: 0xCACACA, 0.0882: 0xFEFEFE, 0.7353: 0xF2F2F2, 0.7941: 0xEEEEEE,
            0.9706: 0xCACACA],
        across: stops![0.025: 0xCACACA, 0.075: 0xF5F5F5, 0.825: 0xF3F3F3, 0.925: 0xE5E5E5,
            0.975: 0xCACACA],
        mark: Some(Color::rgb(0x00, 0x00, 0x00)),
        ..Face::BLANK
    },
    explorer_bar_close_pressed: Face {
        rim: Color::rgb(0x8D, 0x8D, 0x8D),
        down: stops![0.0294: 0x8D8D8D, 0.0882: 0xDBDBDB, 0.1471: 0xE3E3E3, 0.7353: 0xDFDFDF,
            0.9118: 0xECECEC, 0.9706: 0x8D8D8D],
        across: stops![0.025: 0x8D8D8D, 0.075: 0xDDDDDD, 0.925: 0xE4E4E4, 0.975: 0x8D8D8D],
        ..Face::BLANK
    },
    places_bar: RestFaces {
        normal: Face {
            rim: Color::rgb(0xE3, 0xE2, 0xE6),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![ramps::PLACES_BAR_NORMAL_DOWN; 0xE3E2E6, 0xFFFFFF, 0xF8F7FB, 0xF8F7FB,
                0xFFFFFF, 0xC6C5C9],
            ..Face::BLANK
        },
    },
    tray_arrow: ArrowRecipe {
        radius: 8.5,
        rim_width: 1.0,
        rim: [Color::rgb(0x1E, 0x4A, 0x7E), Color::rgb(0x0D, 0x30, 0x58)],
        rim_axis: DOWN,
        shading: BEAD,
        chevron: FINE,
        states: [
            banded(
                [Color::rgb(0x26, 0x70, 0xA8), Color::rgb(0x0A, 0x50, 0x88)],
                Color::rgb(0x2C, 0x74, 0xAC),
                Color::rgb(0x2C, 0x72, 0xAA),
                Color::rgb(0x01, 0x28, 0x46),
                Color::rgb(0x2A, 0x70, 0xA8),
                Color::rgb(0xF0, 0xF8, 0xFF),
            ),
            banded(
                [Color::rgb(0x1E, 0x64, 0x9C), Color::rgb(0x01, 0x34, 0x5C)],
                Color::rgb(0x2C, 0x74, 0xAC),
                Color::rgb(0x2C, 0x72, 0xAA),
                Color::rgb(0x01, 0x04, 0x08),
                Color::rgb(0x2A, 0x70, 0xA8),
                Color::rgb(0x4C, 0x94, 0xCC),
            ),
            banded(
                [Color::rgb(0x10, 0x58, 0x90), Color::rgb(0x01, 0x36, 0x60)],
                Color::rgb(0x22, 0x6A, 0xA2),
                Color::rgb(0x1C, 0x64, 0x9C),
                Color::rgb(0x01, 0x03, 0x06),
                Color::rgb(0x2A, 0x70, 0xA8),
                Color::rgb(0x4C, 0x94, 0xCC),
            ),
        ],
    },
    start_menu: StartMenu {
        band: stops![0.0: 0x5AA2DA, 0.08: 0x3C88C4, 0.5: 0x1C639B, 0.92: 0x0B4A80, 1.0: 0x023056],
        edge: Color::rgb(0x0D, 0x46, 0x75),
        accent: Color::rgb(0x8F, 0xD0, 0xF4),
        band_ink: Color::rgb(0xFF, 0xFF, 0xFF),
        band_shadow: Color::rgb(0x02, 0x22, 0x3F),
        places: Color::rgb(0xDD, 0xEA, 0xF6),
        places_edge: Color::rgb(0x9E, 0xC1, 0xE0),
        places_ink: Color::rgb(0x0A, 0x35, 0x58),
        rule: Color::rgb(0xD5, 0xDC, 0xE3),
    },
    welcome_band: Color::rgb(0x03, 0x26, 0x44),
    welcome_field: Color::rgb(0x2A, 0x6C, 0xA4),
    welcome_glow: Color::rgb(0x2C, 0x79, 0xB8),
    welcome_rule: Color::rgb(0xA9, 0xD4, 0xF2),
    welcome_text: Color::rgb(0xFF, 0xFF, 0xFF),
    welcome_tile_hot: Color::rgb(0x3B, 0x79, 0xAF),
    welcome_tile_frame: Color::rgb(0xEA, 0xF4, 0xFC),
};
