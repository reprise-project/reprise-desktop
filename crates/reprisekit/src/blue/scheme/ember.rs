use super::*;
use crate::theme::Color;

pub const EMBER: Scheme = Scheme {
    name: "ember",
    system: System {
        active_title: Color::rgb(0x34, 0x34, 0x34),
        gradient_active_title: Color::rgb(0x74, 0x74, 0x74),
        inactive_title: Color::rgb(0x74, 0x74, 0x74),
        gradient_inactive_title: Color::rgb(0xC8, 0xC8, 0xC8),
        title_text: Color::rgb(0xFF, 0xFF, 0xFF),
        inactive_title_text: Color::rgb(0xF4, 0xF4, 0xF4),
        button_face: Color::rgb(0xE2, 0xE2, 0xE2),
        button_hilight: Color::rgb(0xFF, 0xFF, 0xFF),
        button_light: Color::rgb(0xE2, 0xE2, 0xE2),
        button_shadow: Color::rgb(0xB4, 0xB4, 0xB4),
        button_dk_shadow: Color::rgb(0x87, 0x87, 0x87),
        button_text: Color::rgb(0x00, 0x00, 0x00),
        background: Color::rgb(0x1A, 0x1A, 0x1A),
        window: Color::rgb(0xFF, 0xFF, 0xFF),
        window_frame: Color::rgb(0x00, 0x00, 0x00),
        window_text: Color::rgb(0x00, 0x00, 0x00),
        hilight: Color::rgb(0xBE, 0xBE, 0xBE),
        hilight_text: Color::rgb(0x00, 0x00, 0x00),
        gray_text: Color::rgb(0x64, 0x64, 0x64),
        menu: Color::rgb(0xFF, 0xFF, 0xFF),
        menu_text: Color::rgb(0x00, 0x00, 0x00),
        desktop_text: Color::rgb(0xFF, 0xFF, 0xFF),
        info_bk: Color::rgb(0xFF, 0xFF, 0xE1),
        info_text: Color::rgb(0x00, 0x00, 0x00),
        menu_hilight: Color::rgb(0xBE, 0xBE, 0xBE),
        menu_bar: Color::rgb(0xDC, 0xDC, 0xDC),
        hot_light: Color::rgb(0x8A, 0x35, 0x01),
        menu_band: Color::rgb(0x2A, 0x2A, 0x2A),
        gradient_menu_band: Color::rgb(0x74, 0x74, 0x74),
        menu_band_top: Color::rgb(0x00, 0x00, 0x00),
    },
    inks: Inks {
        title: Color::rgb(0xFF, 0xFF, 0xFF),
        title_inactive: Color::rgb(0xF4, 0xF4, 0xF4),
        title_shadow: Color::rgb(0x23, 0x18, 0x14),
        start_label: Color::rgb(0xFF, 0xFF, 0xFF),
        start_shadow: Color::rgb(0x00, 0x00, 0x00),
        bar_text: Color::rgb(0xFF, 0xFF, 0xFF),
        task_normal: Color::rgb(0xFF, 0xFF, 0xFF),
        task_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_checked: Color::rgb(0xFF, 0xFF, 0xFF),
        task_checked_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_pressed: Color::rgb(0xFF, 0xFF, 0xFF),
        greyed_label: Color::rgb(0xA1, 0xA1, 0x92),
        group_label: Color::rgb(0xA3, 0x3F, 0x01),
        calendar_letters: Color::rgb(0xFF, 0xFF, 0xFF),
        toolbar_pressed: Color::rgb(0xFF, 0xFF, 0xFF),
        toolbar_disabled: Color::rgb(0xB4, 0xB4, 0xB4),
        toolbar_drop_disabled: Color::rgb(0xC9, 0xC9, 0xC2),
        rebar_label: Color::rgb(0x96, 0x96, 0x96),
        task_title: Color::rgb(0xFF, 0xED, 0xC8),
        task_title_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_link: Color::rgb(0x45, 0x45, 0x45),
        task_link_hot: Color::rgb(0x80, 0x80, 0x80),
        track_tick: Color::rgb(0xA1, 0xA1, 0x92),
        workspace: Color::rgb(0xB4, 0xB4, 0xB4),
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
        task_right: 13,
        tray_edge: 3,
        dialog_drop: DialogDrop { left: 2, right: 0, bottom: 1, caption: 11 },
        radii: Radii { caption: 7.5, tab_item: 3.0, task_group_header: 0.0 },
    },
    caption: FrameFaces {
        normal: Face {
            rim: Color::rgb(0x25, 0x25, 0x25),
            inner: Color::rgb(0x85, 0x85, 0x85),
            down: stops![0.0167: 0x252525, 0.05: 0x858585, 0.0833: 0x6F6F6F, 0.4833: 0x545454,
                0.5167: 0x3D3D3D, 0.95: 0x292929, 0.9833: 0x1B1B1B],
            across: stops![0.0075: 0x252525, 0.0224: 0x858585, 0.0373: 0x3C3C3C, 0.9627: 0x3C3C3C,
                0.9776: 0x858585, 0.9925: 0x252525],
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x25, 0x25, 0x25),
            inner: Color::rgb(0x55, 0x55, 0x55),
            down: stops![0.0167: 0x252525, 0.05: 0x555555, 0.0833: 0x272727, 0.4167: 0x2E2E2E,
                0.65: 0x454545, 0.8833: 0x4C4C4C, 0.95: 0x4C4C4C, 0.9833: 0x393939],
            across: stops![0.0075: 0x252525, 0.0224: 0x555555, 0.0373: 0x414141, 0.0821: 0x3A3A3A,
                0.9179: 0x3A3A3A, 0.9627: 0x414141, 0.9776: 0x555555, 0.9925: 0x252525],
            ..Face::BLANK
        },
    },
    max_caption: FrameFaces {
        normal: Face {
            down: stops![0.0192: 0x252525, 0.0577: 0x858585, 0.0962: 0x6F6F6F, 0.3269: 0x636363,
                0.3654: 0x565656, 0.4038: 0x545454, 0.4423: 0x3D3D3D, 0.9423: 0x292929,
                0.9808: 0x1B1B1B],
            across: stops![0.0075: 0x393939],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.0192: 0x252525, 0.0577: 0x555555, 0.0962: 0x272727, 0.3269: 0x2B2B2B,
                0.4038: 0x393939, 0.5962: 0x454545, 0.9423: 0x4C4C4C, 0.9808: 0x1B1B1B],
            across: stops![0.0075: 0x3F3F3F],
            ..Face::BLANK
        },
    },
    frame_left: FrameFaces {
        normal: Face {
            across: stops![ramps::FRAME_LEFT_NORMAL_ACROSS; 0x1B1B1B, 0x858585, 0x292929, 0x292929],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0x1B1B1B, 0.375: 0x555555, 0.875: 0x4C4C4C],
            ..Face::BLANK
        },
    },
    frame_right: FrameFaces {
        normal: Face {
            across: stops![0.125: 0x1B1B1B, 0.375: 0x292929, 0.625: 0x858585, 0.875: 0x1B1B1B],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0x393939, 0.625: 0x555555, 0.875: 0x1B1B1B],
            ..Face::BLANK
        },
    },
    frame_bottom: FrameFaces {
        normal: Face {
            down: stops![0.125: 0x1B1B1B, 0.375: 0x292929, 0.625: 0x858585, 0.875: 0x1B1B1B],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.125: 0x393939, 0.625: 0x555555, 0.875: 0x252525],
            ..Face::BLANK
        },
    },
    min_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x43, 0x43, 0x43),
            down: stops![0.0238: 0x434343, 0.0714: 0x767676, 0.119: 0x696969, 0.4048: 0x5A5A5A,
                0.5476: 0x3F3F3F, 0.6429: 0x3F3F3F, 0.8333: 0x4F4F4F, 0.9286: 0x7D7D7D,
                0.9762: 0x222222],
            across: stops![0.0238: 0x333333, 0.0714: 0x626262, 0.119: 0x4F4F4F, 0.2143: 0x4F4F4F,
                0.2619: 0x5B5B5B, 0.5476: 0x5B5B5B, 0.5952: 0x4F4F4F, 0.881: 0x4F4F4F,
                0.9286: 0x626262, 0.9762: 0x333333],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x43, 0x43, 0x43),
            down: stops![0.0238: 0x444444, 0.0714: 0x8B8B8B, 0.119: 0x6D6D6D, 0.4048: 0x787878,
                0.4524: 0x717171, 0.5952: 0x727272, 0.6429: 0x5F5F5F, 0.7381: 0x676767,
                0.7857: 0x808080, 0.881: 0x909090, 0.9286: 0xADADAD, 0.9762: 0x474747],
            across: stops![0.0238: 0x363636, 0.0714: 0x7F7F7F, 0.119: 0x5E5E5E, 0.5: 0x858585,
                0.881: 0x5E5E5E, 0.9286: 0x7F7F7F, 0.9762: 0x363636],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x0D, 0x0D, 0x0D),
            down: stops![0.0238: 0x010101, 0.0714: 0x414141, 0.119: 0x2F2F2F, 0.4048: 0x393939,
                0.4524: 0x323232, 0.5952: 0x333333, 0.6429: 0x242424, 0.7381: 0x2A2A2A,
                0.7857: 0x3D3D3D, 0.8333: 0x3D3D3D, 0.9286: 0x676767, 0.9762: 0x181818],
            across: stops![0.0238: 0x0D0D0D, 0.0714: 0x3F3F3F, 0.119: 0x232323, 0.5: 0x454545,
                0.881: 0x232323, 0.9286: 0x3F3F3F, 0.9762: 0x060606],
            mark: Some(Color::rgb(0xBA, 0xBB, 0xBC)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x25, 0x25, 0x25),
            down: stops![0.0238: 0x252525, 0.0714: 0x3B3B3B, 0.119: 0x333333, 0.3095: 0x363636,
                0.4048: 0x424242, 0.8333: 0x525252, 0.9286: 0x5C5C5C, 0.9762: 0x252525],
            across: stops![0.0238: 0x252525, 0.0714: 0x4A4A4A, 0.2619: 0x3F3F3F, 0.881: 0x444444,
                0.9286: 0x4A4A4A, 0.9762: 0x252525],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    close_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x43, 0x43, 0x43),
            down: stops![0.0238: 0x434343, 0.0714: 0xF08D77, 0.119: 0xD9806B, 0.2619: 0xE47459,
                0.4048: 0xE46848, 0.4524: 0xE03719, 0.5952: 0xDB3918, 0.6905: 0xE74B25,
                0.881: 0xEC8F75, 0.9286: 0xF6AE9B, 0.9762: 0x222222],
            across: stops![0.0238: 0x333333, 0.0714: 0xF06A5B, 0.119: 0xDF694F, 0.2143: 0xE46A4C,
                0.3095: 0xDE704A, 0.3571: 0xE07459, 0.5: 0xE47153, 0.6429: 0xE07459,
                0.6905: 0xDE704A, 0.7857: 0xE46A4C, 0.881: 0xDF694F, 0.9286: 0xF06A5B,
                0.9762: 0x333333],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x43, 0x43, 0x43),
            down: stops![0.0238: 0x434343, 0.0714: 0xF5AC99, 0.119: 0xE67C63, 0.2619: 0xF56F4F,
                0.4048: 0xF86540, 0.4524: 0xF93200, 0.5952: 0xF63800, 0.6429: 0xFF4106,
                0.6905: 0xFF4E1F, 0.7381: 0xFF703D, 0.7857: 0xFF8051, 0.881: 0xFC9C84,
                0.9286: 0xFBCFC2, 0.9762: 0x313131],
            across: stops![0.0238: 0x353535, 0.0714: 0xF59384, 0.119: 0xF26644, 0.1667: 0xF86343,
                0.2619: 0xF86846, 0.3095: 0xF77351, 0.4048: 0xF7765A, 0.5: 0xF8734F,
                0.5952: 0xF7765A, 0.6905: 0xF77351, 0.7381: 0xF86846, 0.881: 0xF26644,
                0.9286: 0xF59384, 0.9762: 0x353535],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x43, 0x43, 0x43),
            down: stops![0.0238: 0x434343, 0.0714: 0x97584B, 0.119: 0x802D21, 0.1667: 0x893526,
                0.2619: 0x972F1E, 0.4048: 0x992A16, 0.4524: 0x9B1002, 0.5952: 0x981502,
                0.6429: 0xA01903, 0.7857: 0x9E3920, 0.881: 0x9E4D3C, 0.9286: 0x9E756A,
                0.9762: 0x313131],
            across: stops![0.0238: 0x353535, 0.0714: 0x97503F, 0.119: 0x8B2514, 0.1667: 0x992B1A,
                0.3095: 0x993421, 0.5476: 0x993525, 0.8333: 0x992B1A, 0.881: 0x8B2514,
                0.9286: 0x97503F, 0.9762: 0x353535],
            mark: Some(Color::rgb(0xDD, 0x98, 0x87)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x25, 0x25, 0x25),
            down: stops![0.0238: 0x252525, 0.0714: 0x3B3B3B, 0.119: 0x333333, 0.3095: 0x363636,
                0.4048: 0x424242, 0.8333: 0x525252, 0.9286: 0x5C5C5C, 0.9762: 0x252525],
            across: stops![0.0238: 0x252525, 0.0714: 0x4A4A4A, 0.3571: 0x444444, 0.4048: 0x3B3B3B,
                0.5952: 0x3B3B3B, 0.6429: 0x444444, 0.9286: 0x4A4A4A, 0.9762: 0x252525],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    taskbar: RestFaces {
        normal: Face {
            down: stops![0.0167: 0x252525, 0.05: 0x858585, 0.0833: 0x6F6F6F, 0.4833: 0x545454,
                0.5167: 0x3D3D3D, 0.95: 0x292929, 0.9833: 0x1B1B1B],
            ..Face::BLANK
        },
    },
    start_button: LitFaces {
        normal: Face {
            rim: Color::rgb(0x4E, 0x1F, 0x01),
            inner: Color::rgb(0xFF, 0xDA, 0xC3),
            down: stops![0.0167: 0x4E1F01, 0.05: 0xFFDAC3, 0.0833: 0xFFB586, 0.3167: 0xFB8E4B,
                0.5167: 0xE37633, 0.55: 0xB94C09, 0.7167: 0xBB4E0B, 0.9833: 0xD76A27],
            across: stops![0.0051: 0xC75A17, 0.1061: 0xDD702D, 0.7727: 0xDD702D, 0.8939: 0xD16421,
                0.9343: 0xC55815, 0.9444: 0xB44C1B, 0.9545: 0xA35819, 0.9646: 0x95501A,
                0.9747: 0x8B4C26, 0.9848: 0x65554D, 0.9949: 0x3F3E3E],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x4E, 0x1F, 0x01),
            down: stops![0.0167: 0x4E1F01, 0.05: 0xFFF6EF, 0.0833: 0xFFCBAA, 0.45: 0xFF9756,
                0.5167: 0xFE914E, 0.55: 0xD26522, 0.7167: 0xD66926, 0.9833: 0xFC8F4C],
            across: stops![0.0051: 0xE77A37, 0.1061: 0xFD904D, 0.7727: 0xFD904D, 0.8838: 0xF38643,
                0.9242: 0xEB7E3B, 0.9444: 0xD3692F, 0.9545: 0xCA6836, 0.9747: 0xB65F2F,
                0.9848: 0x736153, 0.9949: 0x3F3E3E],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x4B, 0x1D, 0x01),
            down: stops![0.0167: 0x4B1D01, 0.05: 0x8A3501, 0.0833: 0xDA6D2A, 0.5167: 0xB54805,
                0.55: 0x803201, 0.6167: 0x7A3001, 0.75: 0x883501, 0.9833: 0xB04300],
            across: stops![0.0051: 0x963A01, 0.1061: 0xAD4201, 0.8131: 0xAA4201, 0.9444: 0x963B01,
                0.9646: 0x793A01, 0.9747: 0x7C3F27, 0.9848: 0x6A5747, 0.9949: 0x474544],
            ..Face::BLANK
        },
    },
    task_button: TaskButtonFaces {
        normal: Face {
            down: stops![0.02: 0x6C6C6C, 0.06: 0x5F5F5F, 0.1: 0x7D7D7D, 0.14: 0x747474,
                0.38: 0x626262, 0.46: 0x4C4C4C, 0.54: 0x444444, 0.9: 0x343434, 0.94: 0x252525,
                0.98: 0x0B0B0B],
            across: stops![0.0185: 0x3D3D3D, 0.0556: 0x343434, 0.0926: 0x484848, 0.9074: 0x484848,
                0.9444: 0x343434, 0.9815: 0x3D3D3D],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.02: 0x6C6C6C, 0.06: 0x4A4A4A, 0.1: 0x666666, 0.14: 0x5A5A5A,
                0.38: 0x474747, 0.5: 0x2B2B2B, 0.98: 0x0C0C0C],
            across: stops![0.0185: 0x3D3D3D, 0.0556: 0x282828, 0.9444: 0x282828, 0.9815: 0x3D3D3D],
            ..Face::BLANK
        },
        checked: Face {
            down: stops![0.02: 0x6C6C6C, 0.06: 0x030303, 0.14: 0x444444, 0.42: 0x222222,
                0.46: 0x121212, 0.86: 0x111111, 0.94: 0x1F1F1F, 0.98: 0x727272],
            across: stops![0.0185: 0x3D3D3D, 0.0556: 0x070707, 0.1296: 0x1A1A1A, 0.8704: 0x1A1A1A,
                0.9444: 0x070707, 0.9815: 0x3D3D3D],
            ..Face::BLANK
        },
        checked_hot: Face {
            down: stops![0.02: 0x6C6C6C, 0.06: 0x050505, 0.1: 0x494949, 0.14: 0x6B6B6B,
                0.42: 0x565656, 0.46: 0x444444, 0.7: 0x454545, 0.86: 0x3A3A3A, 0.94: 0x494949,
                0.98: 0x9D9D9D],
            across: stops![0.0185: 0x3D3D3D, 0.0556: 0x0B0B0B, 0.0926: 0x202020, 0.463: 0x474747,
                0.6852: 0x404040, 0.9074: 0x222222, 0.9444: 0x0E0E0E, 0.9815: 0x3D3D3D],
            ..Face::BLANK
        },
    },
    tray_area: RestFaces {
        normal: Face {
            down: stops![0.0167: 0x0E0E0E, 0.05: 0x5F5F5F, 0.0833: 0x484848, 0.4167: 0x363636,
                0.4833: 0x2F2F2F, 0.5167: 0x1D1D1D, 0.9833: 0x101010],
            across: stops![0.125: 0x000000, 0.375: 0x1D1D1D, 0.875: 0x1D1D1D],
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
            rim: Color::rgb(0x4E, 0x4E, 0x4E),
            down: stops![ramps::CHECK_BOX_NORMAL_DOWN; 0x4E4E4E, 0xDDDDDD, 0xF8F8F8, 0x4E4E4E],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x4E, 0x4E, 0x4E),
            down: stops![ramps::CHECK_BOX_HOT_DOWN; 0x4E4E4E, 0xFDD684, 0xFCD37C, 0xE5E5E5,
                0xE5E5E5, 0xF9BB4E, 0xF9B948, 0x4E4E4E],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x4E, 0x4E, 0x4E),
            down: stops![ramps::CHECK_BOX_PRESSED_DOWN; 0x4E4E4E, 0xB2B2B2, 0xDEDEDE, 0x4E4E4E],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC7, 0xC7, 0xC7),
            down: stops![0.0385: 0xC7C7C7, 0.1154: 0xFFFFFF, 0.8846: 0xFFFFFF, 0.9615: 0xC7C7C7],
            ..Face::BLANK
        },
        normal_checked: Face {
            rim: Color::rgb(0x4E, 0x4E, 0x4E),
            down: stops![ramps::CHECK_BOX_NORMAL_CHECKED_DOWN; 0x4E4E4E, 0xDDDDDD, 0xF8F8F8,
                0x4E4E4E],
            mark: Some(Color::rgb(0x3C, 0x3C, 0x3C)),
            ..Face::BLANK
        },
        hot_checked: Face {
            rim: Color::rgb(0x4E, 0x4E, 0x4E),
            down: stops![ramps::CHECK_BOX_HOT_CHECKED_DOWN; 0x4E4E4E, 0xFDD684, 0xFCD37C, 0xE5E5E5,
                0xE5E5E5, 0xF9BB4E, 0xF9B948, 0x4E4E4E],
            mark: Some(Color::rgb(0x3C, 0x3C, 0x3C)),
            ..Face::BLANK
        },
        pressed_checked: Face {
            rim: Color::rgb(0x4E, 0x4E, 0x4E),
            down: stops![ramps::CHECK_BOX_PRESSED_CHECKED_DOWN; 0x4E4E4E, 0xB2B2B2, 0xDEDEDE,
                0x4E4E4E],
            mark: Some(Color::rgb(0x3C, 0x3C, 0x3C)),
            ..Face::BLANK
        },
        disabled_checked: Face {
            rim: Color::rgb(0xC7, 0xC7, 0xC7),
            down: stops![0.0385: 0xC7C7C7, 0.1154: 0xFFFFFF, 0.8846: 0xFFFFFF, 0.9615: 0xC7C7C7],
            mark: Some(Color::rgb(0xC7, 0xC7, 0xC7)),
            ..Face::BLANK
        },
        normal_mixed: Face {
            rim: Color::rgb(0x4E, 0x4E, 0x4E),
            down: stops![ramps::CHECK_BOX_NORMAL_MIXED_DOWN; 0x4E4E4E, 0xDDDDDD, 0xF8F8F8,
                0x4E4E4E],
            mark: Some(Color::rgb(0x3C, 0x3C, 0x3C)),
            ..Face::BLANK
        },
        hot_mixed: Face {
            rim: Color::rgb(0x4E, 0x4E, 0x4E),
            down: stops![ramps::CHECK_BOX_HOT_MIXED_DOWN; 0x4E4E4E, 0xFDD684, 0xFCD37C, 0xE5E5E5,
                0xE5E5E5, 0xF9BB4E, 0xF9B948, 0x4E4E4E],
            mark: Some(Color::rgb(0x3C, 0x3C, 0x3C)),
            ..Face::BLANK
        },
    },
    radio: RadioFaces {
        normal: Face {
            rim: Color::rgb(0x4D, 0x4E, 0x4F),
            down: stops![ramps::RADIO_NORMAL_DOWN; 0x3E4F5D, 0x878787, 0xDDDDDD, 0xF4F4F4, 0x8F8F8F,
                0x3E4F5D],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x4D, 0x4E, 0x4F),
            down: stops![0.0385: 0x3E4F5D, 0.1154: 0x708883, 0.1923: 0xFCD07C, 0.2692: 0xF6D198,
                0.3462: 0xF9CB90, 0.4231: 0xF1C08C, 0.5: 0xF1EBD4, 0.5769: 0xF1BB7C,
                0.7308: 0xF5C263, 0.8077: 0xF9B94E, 0.8846: 0x6F7A51, 0.9615: 0x3E4F5D],
            mark: Some(Color::rgb(0xF1, 0xEF, 0xDF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x4D, 0x4E, 0x4F),
            down: stops![ramps::RADIO_PRESSED_DOWN; 0x3E4F5D, 0x797979, 0xB2B2B2, 0xCBCBCB,
                0xD7D7D7, 0x878787, 0x3E4F5D],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC5, 0xC3, 0xC0),
            down: stops![ramps::RADIO_DISABLED_DOWN; 0xC3C3C1],
            ..Face::BLANK
        },
        normal_checked: Face {
            rim: Color::rgb(0x4D, 0x4E, 0x4F),
            down: stops![ramps::RADIO_NORMAL_CHECKED_DOWN; 0x3E4F5D, 0x878787, 0xDDDDDD, 0xF4F4F4,
                0x8F8F8F, 0x3E4F5D],
            mark: Some(Color::rgb(0x5F, 0x5F, 0x5F)),
            ..Face::BLANK
        },
        hot_checked: Face {
            rim: Color::rgb(0x4D, 0x4E, 0x4F),
            down: stops![0.0385: 0x3E4F5D, 0.1154: 0x708883, 0.1923: 0xFCD07C, 0.2692: 0xF6D198,
                0.3462: 0xF2DF9C, 0.4231: 0xF1D99C, 0.5: 0xF1EBD4, 0.5769: 0xF1D797,
                0.8077: 0xF9B94E, 0.8846: 0x6F7A51, 0.9615: 0x3E4F5D],
            mark: Some(Color::rgb(0x51, 0x51, 0x51)),
            ..Face::BLANK
        },
        pressed_checked: Face {
            rim: Color::rgb(0x4D, 0x4E, 0x4F),
            down: stops![ramps::RADIO_PRESSED_CHECKED_DOWN; 0x3E4F5D, 0x797979, 0xB2B2B2, 0xCBCBCB,
                0xD7D7D7, 0x878787, 0x3E4F5D],
            mark: Some(Color::rgb(0x51, 0x51, 0x51)),
            ..Face::BLANK
        },
        disabled_checked: Face {
            rim: Color::rgb(0xC5, 0xC3, 0xC0),
            down: stops![ramps::RADIO_DISABLED_CHECKED_DOWN; 0xC3C3C1],
            mark: Some(Color::rgb(0xBA, 0xBA, 0xBA)),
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
        normal: Face { rim: Color::rgb(0x96, 0x96, 0x96), ..Face::BLANK },
        disabled: Face {
            rim: Color::rgb(0xC9, 0xC7, 0xBA),
            inner: Color::rgb(0xF5, 0xF4, 0xEA),
            ..Face::BLANK
        },
    },
    list_border: None,
    combo_drop: LitGreyedFaces {
        normal: Face {
            down: stops![0.0263: 0xBABABA, 0.0789: 0xFFFFFF, 0.1316: 0xFFFFFF, 0.2895: 0xF6F6F6,
                0.6053: 0xD3D3D3, 0.8684: 0xD2D2D2, 0.9211: 0xE0E0E0, 0.9737: 0xA4A4A4],
            across: stops![0.0294: 0x9B9B9B, 0.0882: 0xFFFFFF, 0.1471: 0xD2D2D2, 0.8529: 0xD2D2D2,
                0.9118: 0xFFFFFF, 0.9706: 0x9B9B9B],
            mark: Some(Color::rgb(0x32, 0x32, 0x32)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0263: 0x686868, 0.0789: 0xF5E8A1, 0.1316: 0xEFCF86, 0.1842: 0xFDFDFD,
                0.6053: 0xD3D3D3, 0.8684: 0xD2D2D2, 0.9211: 0xF1B860, 0.9737: 0xDA7926],
            across: stops![0.0294: 0x686868, 0.0882: 0xDE8A39, 0.1471: 0xE9BA62, 0.2059: 0xD2D2D2,
                0.7941: 0xD2D2D2, 0.8529: 0xE9BA62, 0.9118: 0xDE8A39, 0.9706: 0x686868],
            mark: Some(Color::rgb(0x32, 0x32, 0x32)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0263: 0x4C4C4C, 0.0789: 0xF8F8F8, 0.1316: 0xC9C9C9, 0.2368: 0xE4E4E4,
                0.2895: 0xE4E4E4, 0.3947: 0xFDFDFD, 0.4474: 0xFFFFFF, 0.8684: 0xFFFFFF,
                0.9211: 0xB6B6B6, 0.9737: 0x4C4C4C],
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
        down: stops![0.0714: 0xBE510E, 0.2143: 0xFFB180, 0.3571: 0xFF9858, 0.5: 0xB94C09,
            0.6429: 0xB94C09, 0.7857: 0xC75A17, 0.9286: 0xBE510E],
        ..Face::BLANK
    },
    trackbar_track: Face {
        down: stops![ramps::TRACKBAR_TRACK_NORMAL_DOWN; 0x9D9C99, 0xF2F1E9, 0xF0EDE0, 0xFFFFFF],
        ..Face::BLANK
    },
    trackbar_thumb: LitGreyedFaces {
        normal: Face {
            rim: Color::rgb(0xC1, 0xC1, 0xC1),
            down: stops![0.0238: 0xC1C1C1, 0.0714: 0x999999, 0.1667: 0x6B6B6B],
            across: stops![0.0455: 0xC1C1C1, 0.1364: 0xDADADA, 0.2273: 0xFFFFFF, 0.4091: 0xDADADA,
                0.5909: 0xDADADA, 0.6818: 0xCCCCCC, 0.7727: 0xCCCCCC, 0.8636: 0xBDBDBD,
                0.9545: 0x848484],
            mark: Some(Color::rgb(0x54, 0x54, 0x54)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xC1, 0xC1, 0xC1),
            down: stops![0.0238: 0xC1C1C1, 0.0714: 0xFBCB74, 0.1667: 0xF9B435],
            across: stops![0.0455: 0xC1C1C1, 0.1364: 0xDADADA, 0.2273: 0xFFFFFF, 0.4091: 0xDADADA,
                0.5909: 0xDADADA, 0.6818: 0xCCCCCC, 0.7727: 0xCCCCCC, 0.8636: 0xBDBDBD,
                0.9545: 0x848484],
            mark: Some(Color::rgb(0xC4, 0x8E, 0x2A)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xC1, 0xC1, 0xC1),
            down: stops![0.0238: 0xC1C1C1, 0.0714: 0x888888, 0.1667: 0x535353],
            across: stops![0.0455: 0xC1C1C1, 0.1364: 0xDADADA, 0.2273: 0xFFFFFF, 0.4091: 0xDADADA,
                0.5909: 0xDADADA, 0.6818: 0xCCCCCC, 0.7727: 0xCCCCCC, 0.8636: 0xBDBDBD,
                0.9545: 0x848484],
            mark: Some(Color::rgb(0x41, 0x41, 0x41)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xCE, 0xCE, 0xCE),
            down: stops![0.0238: 0xCECECE, 0.119: 0xC7C7C7, 0.1667: 0xEFEFEF],
            across: stops![ramps::TRACKBAR_THUMB_DISABLED_ACROSS; 0xCECECE, 0xF2F2F2, 0xEFEFEF,
                0xDEDEDE, 0xB6B6B6],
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
            rim: Color::rgb(0xC1, 0xC1, 0xC1),
            down: stops![0.0455: 0xC1C1C1, 0.1364: 0xDADADA, 0.2273: 0xFFFFFF, 0.5: 0xDADADA,
                0.7727: 0xCCCCCC, 0.8636: 0xBDBDBD, 0.9545: 0x848484],
            across: stops![ramps::TRACKBAR_THUMB_V_NORMAL_ACROSS; 0xC1C1C1, 0x9C9C9C, 0x888888,
                0xDADADA, 0xDADADA, 0x656565, 0x5B5B5B, 0x848484],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xC1, 0xC1, 0xC1),
            down: stops![0.0455: 0xC1C1C1, 0.1364: 0xDADADA, 0.2273: 0xFFFFFF, 0.5: 0xDADADA,
                0.7727: 0xCCCCCC, 0.8636: 0xBDBDBD, 0.9545: 0x848484],
            across: stops![ramps::TRACKBAR_THUMB_V_HOT_ACROSS; 0xC1C1C1, 0xFBCB74, 0xFAC158,
                0xDADADA, 0xDADADA, 0xE2A330, 0xC8912B, 0x848484],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xC1, 0xC1, 0xC1),
            down: stops![0.0455: 0xC1C1C1, 0.1364: 0xDADADA, 0.2273: 0xFFFFFF, 0.5: 0xDADADA,
                0.7727: 0xCCCCCC, 0.8636: 0xBDBDBD, 0.9545: 0x848484],
            across: stops![ramps::TRACKBAR_THUMB_V_PRESSED_ACROSS; 0xC1C1C1, 0x888888, 0x717171,
                0xDADADA, 0xDADADA, 0x4B4B4B, 0x444444, 0x848484],
            ..Face::BLANK
        },
    },
    spin_up: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0xBABABA, 0.1875: 0xFFFFFF, 0.3125: 0xFFFFFF, 0.5625: 0xD2D2D2,
                0.6875: 0xD2D2D2, 0.8125: 0xE0E0E0, 0.9375: 0xA4A4A4],
            across: stops![0.0333: 0x9B9B9B, 0.1: 0xDCDCDC, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xDCDCDC, 0.9667: 0x9B9B9B],
            mark: Some(Color::rgb(0x32, 0x32, 0x32)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0x686868, 0.1875: 0xF5E8A1, 0.3125: 0xF4E39B, 0.4375: 0xF0D38A,
                0.6875: 0xEECA87, 0.8125: 0xE5A254, 0.9375: 0x686868],
            across: stops![0.0333: 0x686868, 0.1: 0xF1D78E, 0.1667: 0xF5E8A1, 0.8333: 0xF5E8A1,
                0.9: 0xF1D78E, 0.9667: 0x686868],
            mark: Some(Color::rgb(0x32, 0x32, 0x32)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x686868, 0.1875: 0xF8F8F8, 0.3125: 0xC9C9C9, 0.4375: 0xFDFDFD,
                0.5625: 0xFFFFFF, 0.6875: 0xFFFFFF, 0.9375: 0x686868],
            across: stops![0.0333: 0x686868, 0.1: 0xDEDEDE, 0.1667: 0xF8F8F8, 0.8333: 0xF8F8F8,
                0.9: 0xDEDEDE, 0.9667: 0x686868],
            mark: Some(Color::rgb(0x32, 0x32, 0x32)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xEB, 0xEB, 0xEB),
            inner: Color::rgb(0xEE, 0xEE, 0xEE),
            down: stops![0.0625: 0xEFEFEF, 0.9375: 0xF2F2F2],
            across: stops![0.0333: 0xF3F3F3, 0.1: 0xF8F8F8, 0.9667: 0xEAEAEA],
            ..Face::BLANK
        },
    },
    spin_down: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0xBABABA, 0.1875: 0xFFFFFF, 0.4375: 0xFDFDFD, 0.5625: 0xF6F6F6,
                0.6875: 0xD2D2D2, 0.8125: 0xE0E0E0, 0.9375: 0xA4A4A4],
            across: stops![0.0333: 0x9B9B9B, 0.1: 0xDCDCDC, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xDCDCDC, 0.9667: 0x9B9B9B],
            mark: Some(Color::rgb(0x32, 0x32, 0x32)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0x686868, 0.1875: 0xF5E8A1, 0.5625: 0xF2DB93, 0.6875: 0xEECA87,
                0.8125: 0xE5A254, 0.9375: 0x686868],
            across: stops![0.0333: 0x686868, 0.1: 0xF1D78E, 0.1667: 0xF5E8A1, 0.8333: 0xF5E8A1,
                0.9: 0xF1D78E, 0.9667: 0x686868],
            mark: Some(Color::rgb(0x32, 0x32, 0x32)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x686868, 0.1875: 0xF8F8F8, 0.3125: 0xC9C9C9, 0.5625: 0xE4E4E4,
                0.6875: 0xFFFFFF, 0.9375: 0x686868],
            across: stops![0.0333: 0x686868, 0.1: 0xDEDEDE, 0.1667: 0xF8F8F8, 0.8333: 0xF8F8F8,
                0.9: 0xDEDEDE, 0.9667: 0x686868],
            mark: Some(Color::rgb(0x32, 0x32, 0x32)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xEA, 0xEA, 0xEA),
            inner: Color::rgb(0xEE, 0xEE, 0xEE),
            down: stops![0.0625: 0xF3F3F3, 0.9375: 0xEAEAEA],
            across: stops![0.0333: 0xEBEBEB, 0.1: 0xF2F2F2, 0.7: 0xF2F2F2, 0.9667: 0xEAEAEA],
            ..Face::BLANK
        },
    },
    help_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x43, 0x43, 0x43),
            down: stops![0.0238: 0x434343, 0.0714: 0x767676, 0.119: 0x696969, 0.4048: 0x5A5A5A,
                0.5476: 0x3F3F3F, 0.6429: 0x3F3F3F, 0.8333: 0x4F4F4F, 0.9286: 0x7D7D7D,
                0.9762: 0x222222],
            across: stops![0.0238: 0x333333, 0.0714: 0x626262, 0.119: 0x4F4F4F, 0.4048: 0x4A4A4A,
                0.4524: 0x5B5B5B, 0.5: 0x5C5C5C, 0.6429: 0x4A4A4A, 0.881: 0x4F4F4F,
                0.9286: 0x626262, 0.9762: 0x333333],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x43, 0x43, 0x43),
            down: stops![0.0238: 0x444444, 0.0714: 0x8B8B8B, 0.119: 0x6D6D6D, 0.3095: 0x686868,
                0.4048: 0x717171, 0.5476: 0x656565, 0.6429: 0x6A6A6A, 0.6905: 0x787878,
                0.7857: 0x767676, 0.881: 0x909090, 0.9286: 0xADADAD, 0.9762: 0x474747],
            across: stops![0.0238: 0x363636, 0.0714: 0x7F7F7F, 0.119: 0x5E5E5E, 0.2619: 0x6C6C6C,
                0.4048: 0x858585, 0.5952: 0x8D8D8D, 0.7381: 0x6B6B6B, 0.881: 0x5E5E5E,
                0.9286: 0x7F7F7F, 0.9762: 0x363636],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x0D, 0x0D, 0x0D),
            down: stops![0.0238: 0x010101, 0.0714: 0x414141, 0.119: 0x2F2F2F, 0.2143: 0x2B2B2B,
                0.4048: 0x323232, 0.4524: 0x2B2B2B, 0.6429: 0x2C2C2C, 0.6905: 0x393939,
                0.7381: 0x333333, 0.8333: 0x3D3D3D, 0.9286: 0x676767, 0.9762: 0x181818],
            across: stops![0.0238: 0x0D0D0D, 0.0714: 0x3F3F3F, 0.119: 0x232323, 0.2619: 0x2E2E2E,
                0.4048: 0x444444, 0.5: 0x444444, 0.5476: 0x4C4C4C, 0.5952: 0x4A4A4A,
                0.7381: 0x2D2D2D, 0.881: 0x232323, 0.9286: 0x3F3F3F, 0.9762: 0x060606],
            mark: Some(Color::rgb(0xBA, 0xBB, 0xBC)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x25, 0x25, 0x25),
            down: stops![0.0238: 0x252525, 0.0714: 0x3B3B3B, 0.119: 0x333333, 0.3095: 0x363636,
                0.4048: 0x424242, 0.8333: 0x525252, 0.9286: 0x5C5C5C, 0.9762: 0x252525],
            across: stops![0.0238: 0x252525, 0.0714: 0x4A4A4A, 0.119: 0x444444, 0.4048: 0x4A4A4A,
                0.5: 0x3C3C3C, 0.5952: 0x4F4F4F, 0.6905: 0x4D4D4D, 0.7381: 0x444444,
                0.9286: 0x4A4A4A, 0.9762: 0x252525],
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
            rim: Color::rgb(0xBE, 0xBE, 0xBE),
            down: stops![0.0132: 0xBEBEBE, 0.0395: 0xFEFEFE, 0.2237: 0xF1F1F1, 0.8816: 0xEBEBEB,
                0.9079: 0xE6E6E6, 0.9605: 0xC5C5C5, 0.9868: 0xBEBEBE],
            across: stops![0.0556: 0xBEBEBE, 0.1667: 0xF0F0F0, 0.6111: 0xEEEEEE, 0.7222: 0xE7E7E7,
                0.8333: 0xDDDDDD, 0.9444: 0xBEBEBE],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x84, 0x84, 0x84),
            down: stops![ramps::TOOLBAR_BUTTON_PRESSED_DOWN; 0x848484, 0xCFCFCF, 0xDDDDDD, 0xD4D4D4,
                0xE3E3E3, 0x848484],
            across: stops![0.0556: 0x848484, 0.1667: 0xD1D1D1, 0.8333: 0xDADADA, 0.9444: 0x848484],
            ..Face::BLANK
        },
        checked: Face {
            rim: Color::rgb(0x79, 0x79, 0x79),
            down: stops![ramps::TOOLBAR_BUTTON_CHECKED_DOWN; 0x797979, 0xFFFFFF, 0xFFFFFF,
                0x797979],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_ACROSS; 0x797979, 0xFFFFFF, 0xFFFFFF,
                0x797979],
            ..Face::BLANK
        },
        checked_hot: Face {
            rim: Color::rgb(0x79, 0x79, 0x79),
            down: stops![0.0132: 0x797979, 0.0395: 0xFFFFFF, 0.8816: 0xFEFEFE, 0.9079: 0xF8F8F8,
                0.9605: 0xD5D5D5, 0.9868: 0x797979],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_HOT_ACROSS; 0x797979, 0xFEFEFE, 0xFCFCFC,
                0xEBEBEB, 0x797979],
            ..Face::BLANK
        },
    },
    toolbar_separator: RestFaces {
        normal: Face { rim: Color::rgb(0xD6, 0xD5, 0xD9), ..Face::BLANK },
    },
    rebar: RestFaces {
        normal: Face {
            rim: Color::rgb(0xB6, 0xB6, 0xB6),
            inner: Color::rgb(0xDB, 0xDB, 0xDB),
            down: stops![0.0385: 0xD8D8D8, 0.8846: 0xD8D8D8, 0.9615: 0xB6B6B6],
            across: stops![0.0016: 0xDBDBDB, 0.9984: 0xD5D5D5],
            ..Face::BLANK
        },
    },
    rebar_band: RestFaces {
        normal: Face {
            down: stops![ramps::REBAR_BAND_NORMAL_DOWN; 0xB4B4B4, 0xF0F0F0],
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
            inner: Color::rgb(0x7E, 0x7E, 0x7E),
            down: stops![ramps::TASK_PANE_NORMAL_DOWN; 0x808080, 0x454545],
            ..Face::BLANK
        },
    },
    task_group_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0xBE, 0x51, 0x0E),
            down: stops![0.0217: 0xBE510E, 0.0652: 0xFFC494, 0.1087: 0xFFA668, 0.2826: 0xFF7F36,
                0.3261: 0xFF7F36, 0.4565: 0xFC621F, 0.5: 0xF05A1A, 0.5435: 0xB94C09,
                0.8043: 0xBE510E, 0.9348: 0xC95C19, 0.9783: 0xBE510E],
            across: stops![0.0027: 0xBE510E, 0.0081: 0xF18441, 0.0135: 0xC95A19, 0.9865: 0xC95A19,
                0.9919: 0xF18441, 0.9973: 0xBE510E],
            ..Face::BLANK
        },
    },
    task_group_body: RestFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            across: stops![ramps::TASK_GROUP_BODY_NORMAL_ACROSS; 0xFFFFFF, 0xF1EEE9, 0xFFFFFF],
            ..Face::BLANK
        },
    },
    task_collapse: Face {
        rim: Color::rgb(0xBE, 0x51, 0x0E),
        inner: Color::rgb(0xFF, 0xC4, 0x94),
        mark: Some(Color::rgb(0xFF, 0xED, 0xC8)),
        ..Face::BLANK
    },
    task_collapse_hot: Face {
        rim: Color::rgb(0xBE, 0x51, 0x0E),
        inner: Color::rgb(0xFF, 0xC4, 0x94),
        mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
        ..Face::BLANK
    },
    explorer_bar_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0xB4, 0xB4, 0xB4),
            across: stops![ramps::EXPLORER_BAR_HEADER_NORMAL_ACROSS; 0xDBDBDB, 0xD5D5D5],
            ..Face::BLANK
        },
    },
    explorer_bar_close_hot: Face {
        rim: Color::rgb(0xBE, 0xBE, 0xBE),
        down: stops![0.0294: 0xBEBEBE, 0.0882: 0xFEFEFE, 0.3235: 0xF1F1F1, 0.7353: 0xEBEBEB,
            0.7941: 0xE6E6E6, 0.9118: 0xC5C5C5, 0.9706: 0xBEBEBE],
        across: stops![0.025: 0xBEBEBE, 0.075: 0xEFEFEF, 0.825: 0xECECEC, 0.925: 0xDBDBDB,
            0.975: 0xBEBEBE],
        mark: Some(Color::rgb(0x00, 0x00, 0x00)),
        ..Face::BLANK
    },
    explorer_bar_close_pressed: Face {
        rim: Color::rgb(0x84, 0x84, 0x84),
        down: stops![0.0294: 0x848484, 0.0882: 0xCFCFCF, 0.1471: 0xD8D8D8, 0.2647: 0xDDDDDD,
            0.7353: 0xD4D4D4, 0.9118: 0xE3E3E3, 0.9706: 0x848484],
        across: stops![0.025: 0x848484, 0.075: 0xD1D1D1, 0.925: 0xDADADA, 0.975: 0x848484],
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
        rim: [Color::rgb(0x43, 0x43, 0x43), Color::rgb(0x2A, 0x2A, 0x2A)],
        rim_axis: DOWN,
        shading: Shading::Banded {
            ring: Some(6.5),
            gloss: (5.0, 2.0, -5.5),
            glow: (5.5, 3.0, 5.0),
        },
        chevron: FINE,
        states: [
            banded(
                [Color::rgb(0x5A, 0x5A, 0x5A), Color::rgb(0x44, 0x44, 0x44)],
                Color::rgb(0x63, 0x63, 0x63),
                Color::rgb(0x5E, 0x5E, 0x5E),
                Color::rgb(0x1A, 0x1A, 0x1A),
                Color::rgb(0x60, 0x60, 0x60),
                Color::rgb(0xBA, 0xBA, 0xBA),
            ),
            banded(
                [Color::rgb(0x4A, 0x4A, 0x4A), Color::rgb(0x26, 0x26, 0x26)],
                Color::rgb(0x63, 0x63, 0x63),
                Color::rgb(0x5E, 0x5E, 0x5E),
                Color::rgb(0x02, 0x02, 0x02),
                Color::rgb(0x60, 0x60, 0x60),
                Color::rgb(0x8C, 0x8C, 0x8C),
            ),
            banded(
                [Color::rgb(0x3E, 0x3E, 0x3E), Color::rgb(0x1E, 0x1E, 0x1E)],
                Color::rgb(0x5A, 0x5A, 0x5A),
                Color::rgb(0x50, 0x50, 0x50),
                Color::rgb(0x02, 0x02, 0x02),
                Color::rgb(0x58, 0x58, 0x58),
                Color::rgb(0x8C, 0x8C, 0x8C),
            ),
        ],
    },
    start_menu: StartMenu {
        band: stops![0.0: 0x8E8E8E, 0.08: 0x707070, 0.5: 0x4E4E4E, 0.92: 0x2E2E2E, 1.0: 0x1C1C1C],
        edge: Color::rgb(0x2C, 0x2C, 0x2C),
        accent: Color::rgb(0xEE, 0x7A, 0x2E),
        band_ink: Color::rgb(0xFF, 0xFF, 0xFF),
        band_shadow: Color::rgb(0x0E, 0x0E, 0x0E),
        places: Color::rgb(0xEB, 0xEB, 0xEB),
        places_edge: Color::rgb(0xBD, 0xBD, 0xBD),
        places_ink: Color::rgb(0x1E, 0x1E, 0x1E),
        rule: Color::rgb(0xDA, 0xDA, 0xDA),
    },
    welcome_band: Color::rgb(0x12, 0x12, 0x12),
    welcome_field: Color::rgb(0x38, 0x38, 0x38),
    welcome_glow: Color::rgb(0x66, 0x66, 0x66),
    welcome_rule: Color::rgb(0xC4, 0xC4, 0xC4),
    welcome_text: Color::rgb(0xFF, 0xFF, 0xFF),
    welcome_tile_hot: Color::rgb(0x54, 0x54, 0x54),
    welcome_tile_frame: Color::rgb(0xE4, 0xE4, 0xE4),
};
