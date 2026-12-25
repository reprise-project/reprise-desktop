use super::*;
use crate::theme::Color;

pub const NAVY: Scheme = Scheme {
    name: "blue",
    system: System {
        active_title: Color::rgb(0x00, 0x47, 0xDF),
        gradient_active_title: Color::rgb(0x38, 0x88, 0xFF),
        inactive_title: Color::rgb(0x76, 0x8E, 0xDE),
        gradient_inactive_title: Color::rgb(0x9A, 0xB3, 0xEA),
        title_text: Color::rgb(0xFF, 0xFF, 0xFF),
        inactive_title_text: Color::rgb(0xD7, 0xE1, 0xF8),
        button_face: Color::rgb(0xEB, 0xEA, 0xD7),
        button_hilight: Color::rgb(0xFF, 0xFF, 0xFF),
        button_light: Color::rgb(0xF0, 0xF0, 0xE1),
        button_shadow: Color::rgb(0xAA, 0xA7, 0x96),
        button_dk_shadow: Color::rgb(0x6E, 0x6D, 0x62),
        button_text: Color::rgb(0x00, 0x00, 0x00),
        background: Color::rgb(0x00, 0x44, 0x94),
        window: Color::rgb(0xFF, 0xFF, 0xFF),
        window_frame: Color::rgb(0x00, 0x00, 0x00),
        window_text: Color::rgb(0x00, 0x00, 0x00),
        hilight: Color::rgb(0x30, 0x61, 0xC1),
        hilight_text: Color::rgb(0xFF, 0xFF, 0xFF),
        gray_text: Color::rgb(0xAA, 0xA7, 0x96),
        menu: Color::rgb(0xFF, 0xFF, 0xFF),
        menu_text: Color::rgb(0x00, 0x00, 0x00),
        desktop_text: Color::rgb(0xFF, 0xFF, 0xFF),
        info_bk: Color::rgb(0xFD, 0xFF, 0xE0),
        info_text: Color::rgb(0x00, 0x00, 0x00),
        menu_hilight: Color::rgb(0x30, 0x61, 0xC1),
        menu_bar: Color::rgb(0xEB, 0xEA, 0xD7),
        hot_light: Color::rgb(0x06, 0x00, 0x7C),
        menu_band: Color::rgb(0x00, 0x00, 0x80),
        gradient_menu_band: Color::rgb(0x00, 0x00, 0xFF),
        menu_band_top: Color::rgb(0x00, 0x00, 0x00),
    },
    inks: Inks {
        title: Color::rgb(0xFF, 0xFF, 0xFF),
        title_inactive: Color::rgb(0xD7, 0xE1, 0xF8),
        title_shadow: Color::rgb(0x0A, 0x11, 0x7F),
        start_label: Color::rgb(0xFF, 0xFF, 0xFF),
        start_shadow: Color::rgb(0x40, 0x4A, 0x10),
        bar_text: Color::rgb(0xFF, 0xFF, 0xFF),
        task_normal: Color::rgb(0xFF, 0xFF, 0xFF),
        task_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_checked: Color::rgb(0xFF, 0xFF, 0xFF),
        task_checked_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_pressed: Color::rgb(0xFF, 0xFF, 0xFF),
        greyed_label: Color::rgb(0x9E, 0x9F, 0x8F),
        group_label: Color::rgb(0x01, 0x3A, 0xD0),
        calendar_letters: Color::rgb(0x00, 0x14, 0x5F),
        toolbar_pressed: Color::rgb(0xFF, 0xFF, 0xFF),
        toolbar_disabled: Color::rgb(0xAA, 0xA7, 0x96),
        toolbar_drop_disabled: Color::rgb(0xC7, 0xC7, 0xC0),
        rebar_label: Color::rgb(0x7C, 0x7A, 0x71),
        task_title: Color::rgb(0x20, 0x53, 0xC2),
        task_title_hot: Color::rgb(0x3D, 0x81, 0xFF),
        task_link: Color::rgb(0x20, 0x53, 0xC2),
        task_link_hot: Color::rgb(0x3D, 0x81, 0xFF),
        track_tick: Color::rgb(0x9E, 0x9F, 0x8F),
        workspace: Color::rgb(0xAA, 0xA7, 0x96),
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
        dialog_drop: DialogDrop { left: 0, right: 0, bottom: 1, caption: 11 },
        radii: Radii { caption: 7.5, tab_item: 3.0, task_group_header: 3.5 },
    },
    caption: FrameFaces {
        normal: Face {
            rim: Color::rgb(0x00, 0x37, 0xCA),
            inner: Color::rgb(0x3A, 0x8B, 0xFF),
            down: stops![0.0167: 0x004BE6, 0.05: 0x3888FF, 0.0833: 0x2683FF, 0.1167: 0x0063FD,
                0.1833: 0x014FE4, 0.25: 0x0047DF, 0.55: 0x0048E5, 0.65: 0x004CF0, 0.75: 0x015BFA,
                0.8833: 0x0057F9, 0.9167: 0x0053F4, 0.9833: 0x0137CA],
            across: stops![0.0075: 0x0010C3, 0.0224: 0x002FD3, 0.0522: 0x0044DB, 0.1716: 0x0256EA,
                0.5448: 0x0049E9, 0.8881: 0x0036DB, 0.9328: 0x0033D3, 0.9627: 0x0023CD,
                0.9776: 0x0020B2, 0.9925: 0x000C87],
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x57, 0x5F, 0xCC),
            inner: Color::rgb(0x95, 0xAC, 0xE7),
            down: stops![0.0167: 0x6484DF, 0.05: 0x95ACE7, 0.0833: 0x9AB3EA, 0.15: 0x7A9AE3,
                0.1833: 0x7795E0, 0.25: 0x758EDD, 0.45: 0x768EDF, 0.8167: 0x7EA1E8,
                0.9833: 0x768BDE],
            across: stops![0.0075: 0x575FCC, 0.0224: 0x7277D7, 0.0672: 0x758BDD, 0.1269: 0x7795E0,
                0.2463: 0x7899E1, 0.9179: 0x7381DA, 0.9478: 0x727CD8, 0.9776: 0x6E6BCC,
                0.9925: 0x5A57C4],
            ..Face::BLANK
        },
    },
    max_caption: FrameFaces {
        normal: Face {
            down: stops![0.0192: 0x3989FF, 0.0577: 0x277CFF, 0.0962: 0x0061FD, 0.1731: 0x014FE4,
                0.25: 0x0148DE, 0.5192: 0x0047EC, 0.75: 0x015DFB, 0.9038: 0x0154F5,
                0.9423: 0x013EDC, 0.9808: 0x0138CA],
            across: stops![0.0075: 0x0013C8, 0.0224: 0x002EDA, 0.0672: 0x004DE4, 0.306: 0x025AF1,
                0.6493: 0x0043E8, 0.9478: 0x0024BD, 0.9776: 0x0021B8, 0.9925: 0x000C8C],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.0192: 0x96ADE8, 0.0577: 0x9AB3EA, 0.0962: 0x85A7E8, 0.1346: 0x7A99E4,
                0.2115: 0x7590DE, 0.5192: 0x7891E1, 0.7885: 0x7EA3E8, 0.9808: 0x768CDE],
            across: stops![0.0075: 0x575FCC, 0.0224: 0x727BD9, 0.0672: 0x758EDD, 0.306: 0x7B9CE4,
                0.6194: 0x7890E1, 0.9478: 0x6E72D0, 0.9776: 0x6F6CCD, 0.9925: 0x5A57C4],
            ..Face::BLANK
        },
    },
    frame_left: FrameFaces {
        normal: Face {
            across: stops![ramps::FRAME_LEFT_NORMAL_ACROSS; 0x000ECA, 0x0826D4, 0x115CEE, 0x0849D8],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0x575FCC, 0.375: 0x7077DB, 0.625: 0x7184DC, 0.875: 0x7184DB],
            ..Face::BLANK
        },
    },
    frame_right: FrameFaces {
        normal: Face {
            across: stops![0.125: 0x003BEC, 0.375: 0x0031D7, 0.625: 0x00159C, 0.875: 0x000C89],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0x717EDB, 0.375: 0x717EDC, 0.625: 0x696CCC, 0.875: 0x4D4BBB],
            ..Face::BLANK
        },
    },
    frame_bottom: FrameFaces {
        normal: Face {
            down: stops![0.125: 0x003BEC, 0.375: 0x0031D7, 0.625: 0x00159C, 0.875: 0x000C89],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.125: 0x717EDB, 0.375: 0x717EDC, 0.625: 0x696CCC, 0.875: 0x4D4BBB],
            ..Face::BLANK
        },
    },
    min_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0x3D69F5, 0.119: 0x5C82F7, 0.1667: 0x5E83F7,
                0.3095: 0x426BF6, 0.4524: 0x3767F5, 0.5952: 0x386FF6, 0.6429: 0x2067F6,
                0.7381: 0x1B64F6, 0.7857: 0x2767F5, 0.8333: 0x205DF2, 0.881: 0x1D50DE,
                0.9286: 0x123BBB, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0x416DF4, 0.119: 0x5179F6, 0.2619: 0x567BF7,
                0.6429: 0x2265F6, 0.7857: 0x1D5DF5, 0.881: 0x1E54E4, 0.9286: 0x1841BA,
                0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0x457AFF, 0.119: 0x6893FF, 0.1667: 0x6893FF,
                0.3571: 0x497DFF, 0.5952: 0x468BFF, 0.6429: 0x3592FF, 0.7381: 0x2F8FFF,
                0.7857: 0x3683FF, 0.8333: 0x2D77FC, 0.881: 0x2364EC, 0.9286: 0x184DC7,
                0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0x487CFF, 0.119: 0x5988FF, 0.2619: 0x628FFF,
                0.4524: 0x4C85FF, 0.5952: 0x3B8AFF, 0.7857: 0x2B7BFF, 0.8333: 0x2D77FC,
                0.881: 0x2969ED, 0.9286: 0x2051C7, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0x002E74, 0.119: 0x003892, 0.1667: 0x003EA3,
                0.2143: 0x003FA8, 0.6905: 0x0051BD, 0.9286: 0x0047B2, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0x002E74, 0.119: 0x003893, 0.1667: 0x003EA5,
                0.6905: 0x004CB7, 0.9286: 0x0046B1, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0x74, 0x9B, 0xD7)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xBD, 0xCB, 0xF3),
            down: stops![0.0238: 0xBBC6ED, 0.0714: 0x5978E7, 0.119: 0x6883E7, 0.1667: 0x6983E7,
                0.4048: 0x5872E8, 0.5952: 0x5779EA, 0.6905: 0x4A77EC, 0.8333: 0x4D77EC,
                0.9286: 0x4467D1, 0.9762: 0xBDC9F2],
            across: stops![0.0238: 0xBAC3ED, 0.0714: 0x5B79E9, 0.119: 0x647FE9, 0.2619: 0x647EE9,
                0.7857: 0x486FE7, 0.881: 0x4A67DF, 0.9286: 0x445CCD, 0.9762: 0xB9BBEB],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    close_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0xE3663E, 0.119: 0xE77E5C, 0.1667: 0xE8805E,
                0.2619: 0xE46C49, 0.3571: 0xE3663F, 0.4524: 0xE36941, 0.6905: 0xE56732,
                0.7857: 0xE45D27, 0.881: 0xCD4B1D, 0.9286: 0xAA3712, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0xE26942, 0.119: 0xE57451, 0.2619: 0xE67553,
                0.5952: 0xE46130, 0.6429: 0xE45C22, 0.7857: 0xE3531D, 0.881: 0xD05022,
                0.9286: 0xAB3D18, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0xFF775E, 0.119: 0xFF917C, 0.1667: 0xFF917D,
                0.3571: 0xFF7A62, 0.5: 0xFF8568, 0.6905: 0xFF8A62, 0.7381: 0xFF8764,
                0.8333: 0xFC7654, 0.881: 0xF06344, 0.9286: 0xD14D32, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0xFF7961, 0.119: 0xFF8873, 0.1667: 0xFF8E79,
                0.3571: 0xFF856D, 0.5476: 0xFF896E, 0.5952: 0xFF8867, 0.8333: 0xFD7052,
                0.881: 0xF16549, 0.9286: 0xD25137, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0x7E2E12, 0.119: 0x9E3917, 0.1667: 0xB13F19,
                0.2143: 0xB6401A, 0.7381: 0xC44E20, 0.9286: 0xBD481D, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0x7C2E12, 0.119: 0x9F3917, 0.1667: 0xB33F19,
                0.7381: 0xC44E20, 0.9286: 0xBD481D, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xDC, 0x9A, 0x84)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xBD, 0xCB, 0xF3),
            down: stops![0.0238: 0xBBC6ED, 0.0714: 0xAC7589, 0.119: 0xAE7F98, 0.1667: 0xAE809A,
                0.3571: 0xAC7189, 0.7857: 0xAF7482, 0.881: 0xA66C7B, 0.9286: 0x936577,
                0.9762: 0xBDC9F2],
            across: stops![0.0238: 0xBAC3ED, 0.0714: 0xAC768C, 0.1667: 0xAE7E98, 0.6905: 0xAC6C79,
                0.8333: 0xAA6678, 0.881: 0xA46278, 0.9286: 0x915A74, 0.9762: 0xB9BBEB],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    taskbar: RestFaces {
        normal: Face {
            down: stops![0.0167: 0x2D5DD4, 0.05: 0x337CE9, 0.0833: 0x4588E5, 0.1167: 0x2C6FE4,
                0.1833: 0x2352D3, 0.2167: 0x224ED2, 0.85: 0x2256DF, 0.9167: 0x2250D5,
                0.9833: 0x1839A1],
            ..Face::BLANK
        },
    },
    start_button: LitFaces {
        normal: Face {
            rim: Color::rgb(0x39, 0x80, 0x3E),
            inner: Color::rgb(0x63, 0xA5, 0x66),
            down: stops![0.0167: 0x39803E, 0.05: 0x63A566, 0.0833: 0x8ABD8E, 0.1167: 0x88BC8B,
                0.25: 0x4F9A52, 0.35: 0x409445, 0.45: 0x3A953F, 0.65: 0x3BAC3F, 0.75: 0x3CAE41,
                0.85: 0x39A33E, 0.95: 0x2D7F34, 0.9833: 0x277142],
            across: stops![0.0052: 0x196147, 0.0155: 0x3A873E, 0.0258: 0x449448, 0.0979: 0x37953B,
                0.1082: 0x3CA041, 0.7887: 0x3CA041, 0.799: 0x44A248, 0.8918: 0x3A933E,
                0.9639: 0x27752B, 0.9845: 0x1C5E21, 0.9948: 0x105C3A],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x20, 0x88, 0x30),
            down: stops![0.0167: 0x208830, 0.0833: 0x87CB8B, 0.1167: 0x88CC8A, 0.2167: 0x59B65F,
                0.3167: 0x44AA49, 0.45: 0x3BAE40, 0.65: 0x3DCA44, 0.7833: 0x3DC944,
                0.8833: 0x3AB640, 0.95: 0x309635, 0.9833: 0x2C843C],
            across: stops![0.0052: 0x166D46, 0.0155: 0x3A9E3F, 0.0361: 0x49B34E, 0.0567: 0x3CB142,
                0.0979: 0x38B23E, 0.1082: 0x40B546, 0.7887: 0x40B546, 0.799: 0x45B84B,
                0.8918: 0x3CA441, 0.9536: 0x2A892F, 0.9742: 0x217726, 0.9845: 0x1C6928,
                0.9948: 0x18614E],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x10, 0x5B, 0x14),
            down: stops![0.0167: 0x062407, 0.0833: 0x315532, 0.1167: 0x376C3A, 0.1833: 0x2A802E,
                0.25: 0x1D7B22, 0.5833: 0x118616, 0.7833: 0x128F18, 0.8833: 0x1F9325,
                0.9167: 0x208D26, 0.95: 0x1F7423, 0.9833: 0x105B14],
            across: stops![0.0052: 0x07410A, 0.0155: 0x125216, 0.0361: 0x17631B, 0.0567: 0x146D19,
                0.0979: 0x136F18, 0.1082: 0x157F1B, 0.7887: 0x157F1B, 0.799: 0x1D8923,
                0.8814: 0x19871F, 0.9639: 0x107415, 0.9742: 0x0E6F12, 0.9845: 0x0C570F,
                0.9948: 0x0C5226],
            ..Face::BLANK
        },
    },
    task_button: TaskButtonFaces {
        normal: Face {
            down: stops![0.02: 0x2D66D9, 0.06: 0x4386F7, 0.1: 0x4980F1, 0.18: 0x3876F4,
                0.26: 0x3672F4, 0.9: 0x3473F4, 0.94: 0x2D60E3, 0.98: 0x254AB4],
            across: stops![0.0278: 0x2C5BDC, 0.0833: 0x5B91F6, 0.1389: 0x3D7AF4, 0.1944: 0x3576F4,
                0.6944: 0x3475F4, 0.8611: 0x346EF3, 0.9167: 0x3166EA, 0.9722: 0x2549AA],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.02: 0x2B56AE, 0.06: 0x87B8FF, 0.1: 0x71A9FF, 0.18: 0x579CFF,
                0.42: 0x5096FF, 0.86: 0x5599FF, 0.94: 0x2170FF, 0.98: 0x1C3992],
            across: stops![0.0278: 0x1F45A7, 0.0833: 0x8ABEFF, 0.1389: 0x6CA7FF, 0.1944: 0x5998FF,
                0.5833: 0x509BFF, 0.8056: 0x5194FF, 0.8611: 0x468BFF, 0.9167: 0x2876FF,
                0.9722: 0x1E3988],
            ..Face::BLANK
        },
        checked: Face {
            down: stops![0.02: 0x1D59CF, 0.06: 0x12348E, 0.14: 0x1546B8, 0.82: 0x1946B4,
                0.94: 0x204DB3, 0.98: 0x0C33A5],
            across: stops![0.0278: 0x08236D, 0.1389: 0x1644B4, 0.6389: 0x1646B5, 0.9167: 0x1E4CB3,
                0.9722: 0x0E339B],
            ..Face::BLANK
        },
        checked_hot: Face {
            down: stops![0.02: 0x1D59CF, 0.06: 0x1A47BA, 0.1: 0x1B51CF, 0.14: 0x2860ED,
                0.82: 0x2D61E9, 0.9: 0x3168E7, 0.94: 0x2760E4, 0.98: 0x0C33A5],
            across: stops![0.0278: 0x08236D, 0.0833: 0x1B47BE, 0.1389: 0x295FEA, 0.8611: 0x2D63E7,
                0.9167: 0x245DE4, 0.9722: 0x0E339B],
            ..Face::BLANK
        },
    },
    tray_area: RestFaces {
        normal: Face {
            down: stops![0.0167: 0x094FC4, 0.05: 0x11A0F0, 0.0833: 0x14ACF3, 0.1167: 0x1291EA,
                0.1833: 0x1283E3, 0.6167: 0x0D7FE5, 0.8167: 0x0E91EB, 0.8833: 0x118EE4,
                0.95: 0x1577D3, 0.9833: 0x094FC4],
            across: stops![0.125: 0x0A294F, 0.375: 0x1DB1E5, 0.625: 0x1DBAF5, 0.875: 0x0F82E5],
            ..Face::BLANK
        },
    },
    push_button: PushButtonFaces {
        normal: Face {
            halo: Some((Color::rgb(0x78, 0x71, 0x4A), 29)),
            down: stops![0.0652: 0x003570, 0.1087: 0xFFFFFF, 0.7609: 0xEFEFEB, 0.8043: 0xEBECE5,
                0.8913: 0xD5CFC4, 0.9348: 0x003570, 0.9783: 0xFFFFFF],
            across: stops![0.02: 0x003570, 0.0333: 0xF3F4EF, 0.94: 0xEFF2ED, 0.9667: 0xE7E5DE,
                0.98: 0x003570],
            ..Face::BLANK
        },
        hot: Face {
            halo: Some((Color::rgb(0x78, 0x71, 0x4A), 29)),
            down: stops![0.0652: 0x003570, 0.1087: 0xFFF2CD, 0.1522: 0xFDDD85, 0.1957: 0xFCFDFB,
                0.8043: 0xEBECE5, 0.8478: 0xF8BB2B, 0.8913: 0xE09F00, 0.9348: 0x003570,
                0.9783: 0xFFFFFF],
            across: stops![0.02: 0x003570, 0.0333: 0xFCD269, 0.0467: 0xFCD46D, 0.06: 0xF2F5EE,
                0.94: 0xEFF2ED, 0.9533: 0xFBD56E, 0.9667: 0xFCD269, 0.98: 0x003570],
            ..Face::BLANK
        },
        pressed: Face {
            halo: Some((Color::rgb(0x78, 0x71, 0x4A), 29)),
            down: stops![0.0652: 0x003570, 0.1087: 0xD0CBC0, 0.1957: 0xE4E3DE, 0.2391: 0xE5E5DF,
                0.7609: 0xDEDFD6, 0.8913: 0xF2EFED, 0.9348: 0x003570, 0.9783: 0xFFFFFF],
            across: stops![0.02: 0x003570, 0.0333: 0xD6D3C9, 0.06: 0xE0DFD9, 0.9667: 0xE4E2DB,
                0.98: 0x003570],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC7, 0xC6, 0xB8),
            halo: Some((Color::rgb(0xFF, 0xFF, 0xFF), 6)),
            down: stops![0.0652: 0xC7C6B8, 0.1087: 0xF5F4E9, 0.8913: 0xF5F4E9, 0.9348: 0xC7C6B8],
            across: stops![0.02: 0xC7C6B8, 0.0333: 0xF5F4E9, 0.9667: 0xF5F4E9, 0.98: 0xC7C6B8],
            ..Face::BLANK
        },
        default: Face {
            halo: Some((Color::rgb(0x78, 0x71, 0x4A), 29)),
            down: stops![0.0652: 0x003570, 0.1087: 0xCCE4FF, 0.1522: 0xBAD0F6, 0.1957: 0xFCFDFB,
                0.8043: 0xEBECE5, 0.8478: 0x86A6E3, 0.8913: 0x6578EE, 0.9348: 0x003570,
                0.9783: 0xFFFFFF],
            across: stops![0.02: 0x003570, 0.0333: 0x9FB9EB, 0.0467: 0x9FBAEB, 0.06: 0xF2F5EE,
                0.94: 0xEFF2ED, 0.9533: 0xA0BAEC, 0.9667: 0xA0BAEC, 0.98: 0x003570],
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
            down: stops![0.0385: 0xC8C7B9, 0.1154: 0xFFFFFF, 0.8846: 0xFFFFFF, 0.9615: 0xC8C7B9],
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
            down: stops![0.0385: 0xC8C7B9, 0.1154: 0xFFFFFF, 0.8846: 0xFFFFFF, 0.9615: 0xC8C7B9],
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
    group_box: Face { rim: Color::rgb(0xCE, 0xCF, 0xBD), ..Face::BLANK },
    scroll_arrow_up: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xFFFFFF, 0.0882: 0xCEDCFC, 0.1471: 0xE0E8FE, 0.3235: 0xCED9FC,
                0.7941: 0xB5C6F9, 0.8529: 0xB5C1F1, 0.9118: 0xFFFFFF, 0.9706: 0x91ABD8],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0xC8D4F9, 0.2059: 0xD9E3FE,
                0.7353: 0xBCCBFC, 0.8529: 0xB8C7F4, 0.9118: 0xFFFFFF, 0.9706: 0xBBC8D9],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xFFFFFF, 0.0882: 0xB2C2EA, 0.1471: 0xFEFFFF, 0.3235: 0xE4F4FF,
                0.7941: 0xC3D9FC, 0.8529: 0x90A1DE, 0.9118: 0xFFFFFF, 0.9706: 0x7FA0D8],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0xA8B9E8, 0.2059: 0xF7FFFF,
                0.3824: 0xE2F3FF, 0.7941: 0xCBDFFC, 0.8529: 0x95A8E0, 0.9118: 0xFFFFFF,
                0.9706: 0xB4C4D9],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xFFFFFF, 0.0882: 0x9FA7DB, 0.1471: 0x6A84F1, 0.4412: 0x7C94F1,
                0.5: 0x8A9BF3, 0.7941: 0x8A96EF, 0.8529: 0xB5C1F1, 0.9118: 0xFFFFFF,
                0.9706: 0x91ABD8],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0x959BDC, 0.2059: 0x6A8AF1,
                0.3235: 0x789BF0, 0.5588: 0x8D9FEF, 0.6765: 0x91A1EF, 0.7941: 0x8697EF,
                0.8529: 0xB8C7F4, 0.9118: 0xFFFFFF, 0.9706: 0xBBC8D9],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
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
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0xC8D4F9, 0.2059: 0xD9E3FE,
                0.7941: 0xB7C9FB, 0.8529: 0xB6C4F2, 0.9118: 0xFFFFFF, 0.9706: 0x85A0D7],
            across: stops![0.0294: 0xFFFFFF, 0.0882: 0xCEDCFC, 0.1471: 0xE0E8FE, 0.2647: 0xD2DEFC,
                0.7353: 0xC0CEFC, 0.8529: 0xB7C4F3, 0.9118: 0xFFFFFF, 0.9706: 0xCDD5DC],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0xA8B9E8, 0.2059: 0xF7FFFF,
                0.7941: 0xC6DDFB, 0.8529: 0x93A6DE, 0.9118: 0xFFFFFF, 0.9706: 0x7092D5],
            across: stops![0.0294: 0xFFFFFF, 0.0882: 0xB2C2EA, 0.1471: 0xFEFFFF, 0.3824: 0xE4F4FF,
                0.7353: 0xD2E6FC, 0.7941: 0xCBDFFC, 0.8529: 0x94A5DF, 0.9118: 0xFFFFFF,
                0.9706: 0xC8D5DE],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0x959BDC, 0.2059: 0x6A8AF1,
                0.3824: 0x789BF0, 0.5588: 0x8A9BF3, 0.6765: 0x8A99EF, 0.7941: 0x94A4ED,
                0.8529: 0xB6C4F2, 0.9118: 0xFFFFFF, 0.9706: 0x85A0D7],
            across: stops![0.0294: 0xFFFFFF, 0.0882: 0x9FA7DB, 0.1471: 0x6A84F1, 0.3235: 0x7894F0,
                0.6176: 0x8A96EF, 0.7941: 0x7C8DF1, 0.8529: 0xB7C4F3, 0.9118: 0xFFFFFF,
                0.9706: 0xCDD5DC],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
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
            down: stops![0.0227: 0xFFFFFF, 0.0682: 0xBECCF7, 0.1136: 0xCFDDFE, 0.2045: 0xC3D2FC,
                0.8409: 0xC4D1FD, 0.8864: 0xB7C4F3, 0.9318: 0xFFFFFF, 0.9773: 0x7998D2],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0xB5C5F6, 0.2059: 0xC6D2FC,
                0.3235: 0xC6D2FB, 0.6176: 0xC0CEFC, 0.7941: 0xB4C8FB, 0.8529: 0xB7C6F3,
                0.9118: 0xFFFFFF, 0.9706: 0x9CB0D1],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0227: 0xFFFFFF, 0.0682: 0xB2CEFF, 0.1136: 0xDFEBFF, 0.2045: 0xD4E4FF,
                0.8409: 0xD7E5FF, 0.8864: 0xA9C8FF, 0.9318: 0xFFFFFF, 0.9773: 0x7998D2],
            across: stops![0.0294: 0xE1ECFF, 0.0882: 0xFFFFFF, 0.1471: 0xA9C8FF, 0.2059: 0xD7E5FF,
                0.6176: 0xD4E4FF, 0.7941: 0xCADDFF, 0.8529: 0xA9C8FF, 0.9118: 0xFFFFFF,
                0.9706: 0x9CB0D1],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0227: 0xFFFFFF, 0.0682: 0xB2CEFF, 0.1136: 0xDFEBFF, 0.2045: 0xD4E4FF,
                0.8409: 0xD7E5FF, 0.8864: 0xA9C8FF, 0.9318: 0xFFFFFF, 0.9773: 0x7998D2],
            across: stops![0.0294: 0xE1ECFF, 0.0882: 0xFFFFFF, 0.1471: 0xA9C8FF, 0.2059: 0xD7E5FF,
                0.6176: 0xD4E4FF, 0.7941: 0xCADDFF, 0.8529: 0xA9C8FF, 0.9118: 0xFFFFFF,
                0.9706: 0x9CB0D1],
            ..Face::BLANK
        },
        disabled: Face {
            down: stops![0.0227: 0xFFFFFF, 0.0682: 0xBECCF7, 0.1136: 0xCFDDFE, 0.2045: 0xC3D2FC,
                0.8409: 0xC4D1FD, 0.8864: 0xB7C4F3, 0.9318: 0xFFFFFF, 0.9773: 0x7998D2],
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0xB5C5F6, 0.2059: 0xC6D2FC,
                0.3235: 0xC6D2FB, 0.6176: 0xC0CEFC, 0.7941: 0xB4C8FB, 0.8529: 0xB7C6F3,
                0.9118: 0xFFFFFF, 0.9706: 0x9CB0D1],
            ..Face::BLANK
        },
    },
    scroll_thumb_h: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0xB5C5F6, 0.2059: 0xC6D2FC,
                0.3235: 0xC6D2FB, 0.6176: 0xC0CEFC, 0.7941: 0xB4C8FB, 0.8529: 0xB7C6F3,
                0.9118: 0xFFFFFF, 0.9706: 0x9CB0D1],
            across: stops![0.0227: 0xFFFFFF, 0.0682: 0xBECCF7, 0.1136: 0xCFDDFE, 0.2045: 0xC3D2FC,
                0.8409: 0xC4D1FD, 0.8864: 0xB7C4F3, 0.9318: 0xFFFFFF, 0.9773: 0x7998D2],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xE1ECFF, 0.0882: 0xFFFFFF, 0.1471: 0xA9C8FF, 0.2059: 0xD7E5FF,
                0.6176: 0xD4E4FF, 0.7941: 0xCADDFF, 0.8529: 0xA9C8FF, 0.9118: 0xFFFFFF,
                0.9706: 0x9CB0D1],
            across: stops![0.0227: 0xFFFFFF, 0.0682: 0xB2CEFF, 0.1136: 0xDFEBFF, 0.2045: 0xD4E4FF,
                0.8409: 0xD7E5FF, 0.8864: 0xA9C8FF, 0.9318: 0xFFFFFF, 0.9773: 0x7998D2],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xE1ECFF, 0.0882: 0xFFFFFF, 0.1471: 0xA9C8FF, 0.2059: 0xD7E5FF,
                0.6176: 0xD4E4FF, 0.7941: 0xCADDFF, 0.8529: 0xA9C8FF, 0.9118: 0xFFFFFF,
                0.9706: 0x9CB0D1],
            across: stops![0.0227: 0xFFFFFF, 0.0682: 0xB2CEFF, 0.1136: 0xDFEBFF, 0.2045: 0xD4E4FF,
                0.8409: 0xD7E5FF, 0.8864: 0xA9C8FF, 0.9318: 0xFFFFFF, 0.9773: 0x7998D2],
            ..Face::BLANK
        },
        disabled: Face {
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xFFFFFF, 0.1471: 0xB5C5F6, 0.2059: 0xC6D2FC,
                0.3235: 0xC6D2FB, 0.6176: 0xC0CEFC, 0.7941: 0xB4C8FB, 0.8529: 0xB7C6F3,
                0.9118: 0xFFFFFF, 0.9706: 0x9CB0D1],
            across: stops![0.0227: 0xFFFFFF, 0.0682: 0xBECCF7, 0.1136: 0xCFDDFE, 0.2045: 0xC3D2FC,
                0.8409: 0xC4D1FD, 0.8864: 0xB7C4F3, 0.9318: 0xFFFFFF, 0.9773: 0x7998D2],
            ..Face::BLANK
        },
    },
    scroll_grip_v: ScrollGripFaces {
        normal: Face {
            rim: Color::rgb(0xED, 0xF4, 0xFE),
            down: stops![0.0625: 0xEDF4FE, 0.1875: 0x89A8F8],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xFC, 0xFE, 0xFF),
            down: stops![0.0625: 0xFCFEFF, 0.1875: 0x99BEFF],
            ..Face::BLANK
        },
        disabled: Some(Face {
            rim: Color::rgb(0xED, 0xF4, 0xFE),
            down: stops![0.0625: 0xEDF4FE, 0.1875: 0x89A8F8],
            ..Face::BLANK
        }),
    },
    scroll_track_v: ScrollTrackFaces {
        normal: Face {
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xF3F1EB, 0.7941: 0xFEFEFC, 0.9118: 0xFEFEFC,
                0.9706: 0xEDEEE4],
            ..Face::BLANK
        },
        pressed: Face {
            across: stops![0.0294: 0xD6D5C0, 0.0882: 0xE2DED1, 0.7941: 0xFDFDF7, 0.9118: 0xFDFDF7,
                0.9706: 0xD6D5C0],
            ..Face::BLANK
        },
        disabled: Face {
            across: stops![0.0294: 0xEDEEE4, 0.0882: 0xF3F1EB, 0.7941: 0xFEFEFC, 0.9118: 0xFEFEFC,
                0.9706: 0xEDEEE4],
            ..Face::BLANK
        },
    },
    scroll_track_h: ScrollTrackFaces {
        normal: Face {
            rim: Color::rgb(0xFE, 0xFE, 0xFC),
            inner: Color::rgb(0xFE, 0xFE, 0xFC),
            halo: None,
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xF3F1EB, 0.7941: 0xFEFEFC, 0.9118: 0xFEFEFC,
                0.9706: 0xEDEEE4],
            across: stops![ramps::SCROLL_TRACK_H_NORMAL_ACROSS; 0xFCFBF9],
            mark: None,
        },
        pressed: Face {
            rim: Color::rgb(0xFD, 0xFD, 0xF7),
            inner: Color::rgb(0xFD, 0xFD, 0xF7),
            halo: None,
            down: stops![0.0294: 0xD6D5C0, 0.0882: 0xE2DED1, 0.7941: 0xFDFDF7, 0.9118: 0xFDFDF7,
                0.9706: 0xD6D5C0],
            across: stops![ramps::SCROLL_TRACK_H_PRESSED_ACROSS; 0xF5F7F0],
            mark: None,
        },
        disabled: Face {
            rim: Color::rgb(0xFE, 0xFE, 0xFC),
            inner: Color::rgb(0xFE, 0xFE, 0xFC),
            halo: None,
            down: stops![0.0294: 0xEDEEE4, 0.0882: 0xF3F1EB, 0.7941: 0xFEFEFC, 0.9118: 0xFEFEFC,
                0.9706: 0xEDEEE4],
            across: stops![ramps::SCROLL_TRACK_H_DISABLED_ACROSS; 0xFCFBF9],
            mark: None,
        },
    },
    edit_border: GreyedFaces {
        normal: Face { rim: Color::rgb(0x7C, 0x98, 0xB7), ..Face::BLANK },
        disabled: Face {
            rim: Color::rgb(0xC7, 0xC6, 0xB8),
            inner: Color::rgb(0xF5, 0xF4, 0xE9),
            ..Face::BLANK
        },
    },
    list_border: None,
    combo_drop: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xC8D4F9, 0.0882: 0xD9E3FE, 0.8529: 0xBCCBFC, 0.9706: 0xB6C4F2],
            across: stops![0.0333: 0xC2CFF7, 0.1: 0xD2DEFC, 0.5: 0xC6D1FB, 0.6333: 0xB9C9FD,
                0.8333: 0xB9C9FD, 0.9667: 0xBAC7F3],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xA8B9E8, 0.0882: 0xF7FFFF, 0.2059: 0xE8FAFF, 0.7941: 0xD2E6FC,
                0.9118: 0xC6DDFB, 0.9706: 0x93A6DE],
            across: stops![0.0333: 0xA2B3E6, 0.1: 0xEDFBFF, 0.3: 0xDCEEFE, 0.5: 0xDBEAFD,
                0.6333: 0xCBE1FC, 0.9: 0xCBDFFC, 0.9667: 0x98A9DF],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0x959BDC, 0.0882: 0x6A8AF1, 0.3235: 0x789BF0, 0.6765: 0x8D9CF2,
                0.8529: 0x8D9CEF, 0.9118: 0x94A4ED, 0.9706: 0xB6C4F2],
            across: stops![0.0333: 0x8E94D9, 0.1: 0x6F8DF2, 0.2333: 0x789BF0, 0.3667: 0x7F9FF0,
                0.4333: 0x8DAAF2, 0.7667: 0x97A3ED, 0.9: 0x8D9CEF, 0.9667: 0xBAC7F3],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xE5, 0xE5, 0xDC),
            inner: Color::rgb(0xEA, 0xEB, 0xE3),
            down: stops![0.0294: 0xEDEDE7, 0.1471: 0xF4F5F0, 0.8529: 0xEBECE5, 0.9706: 0xE5E5DC],
            across: stops![0.0333: 0xEBECE4, 0.1: 0xF2F4ED, 0.9667: 0xE6E7DD],
            ..Face::BLANK
        },
    },
    tab_item: TabItemFaces {
        normal: Face {
            rim: Color::rgb(0x8E, 0xA3, 0xB2),
            down: stops![0.0833: 0xFFFFFF, 0.3611: 0xF5F6F3, 0.9167: 0xEFEFEB, 0.9722: 0xEBECE5],
            across: stops![0.0: 0xFFFFFF, 0.625: 0xFFFFFF, 0.7083: 0xFAF8F6, 0.7917: 0xF3F0EE],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x9A, 0xAD, 0xB8),
            down: stops![0.0833: 0xFFD137, 0.1666: 0xFFD037, 0.1667: 0xFCFDFB, 0.3611: 0xF5F6F3,
                0.9167: 0xEFEFEB, 0.9722: 0xEBECE5],
            across: stops![0.0: 0xFFFFFF, 0.625: 0xFFFFFF, 0.7083: 0xFAF8F6, 0.7917: 0xF3F0EE],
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
            inner: Color::rgb(0xFC, 0xFE, 0xFE),
            down: stops![0.0: 0xFCFEFE, 0.6: 0xF5F3ED],
            across: stops![ramps::TAB_PANE_NORMAL_ACROSS; 0xCFCDBD, 0xE2E0CE],
            ..Face::BLANK
        },
    },
    progress_bar: Face {
        down: stops![ramps::PROGRESS_BAR_NORMAL_DOWN; 0x666667, 0xBCBCBD, 0xEEEDEE, 0xFFFFFF,
            0xFFFFFF, 0xEEEDEE, 0x666667],
        ..Face::BLANK
    },
    progress_chunk: Face {
        down: stops![0.0714: 0xA8ECAD, 0.3571: 0x4AD953, 0.5: 0x2CD037, 0.6429: 0x3DD648,
            0.7857: 0x71E179, 0.9286: 0x8BE691],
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
            across: stops![0.0455: 0xB3C1CB, 0.1364: 0xF6F7F4, 0.6818: 0xEFF2ED, 0.8636: 0xC1C1BE,
                0.9545: 0x748490],
            mark: Some(Color::rgb(0x17, 0x8D, 0x1B)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0238: 0xB3C1CB, 0.0714: 0xFBD070, 0.1667: 0xF9BC30],
            across: stops![0.0455: 0xB3C1CB, 0.1364: 0xF6F7F4, 0.6818: 0xF4F2ED, 0.8636: 0xC1C1BE,
                0.9545: 0x748490],
            mark: Some(Color::rgb(0xC0, 0x93, 0x29)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0238: 0xB3C1CB, 0.0714: 0x5EB458, 0.1667: 0x1B9112],
            across: stops![0.0455: 0xB3C1CB, 0.1364: 0xF6F7F4, 0.6818: 0xEFF2ED, 0.8636: 0xC1C1BE,
                0.9545: 0x748490],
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
            down: stops![0.0455: 0xB3C1CB, 0.1364: 0xF6F7F4, 0.6818: 0xF2F5EE, 0.8636: 0xC1C1BE,
                0.9545: 0x748490],
            across: stops![ramps::TRACKBAR_THUMB_V_NORMAL_ACROSS; 0xB3C1CB, 0x62D268, 0x42CA47,
                0xF2F5EE, 0xF2F5EE, 0x1CAA21, 0x19961E, 0x748490],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0455: 0xB3C1CB, 0.1364: 0xF6F7F4, 0.6818: 0xF2F5EE, 0.8636: 0xC1C1BE,
                0.9545: 0x748490],
            across: stops![ramps::TRACKBAR_THUMB_V_HOT_ACROSS; 0xB3C1CB, 0xFBD070, 0xFAC854,
                0xF2F5EE, 0xF2F5EE, 0xE1AA2C, 0xC4962A, 0x748490],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB3, 0xC1, 0xCB),
            down: stops![0.0455: 0xB3C1CB, 0.1364: 0xF6F7F4, 0.6818: 0xF2F5EE, 0.8636: 0xC1C1BE,
                0.9545: 0x748490],
            across: stops![ramps::TRACKBAR_THUMB_V_PRESSED_ACROSS; 0xB3C1CB, 0x5EB458, 0x41A33A,
                0xF2F5EE, 0xF2F5EE, 0x188310, 0x16760F, 0x748490],
            ..Face::BLANK
        },
    },
    spin_up: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0xC2CEF7, 0.1875: 0xD2DEFC, 0.5625: 0xC5D2FB, 0.9375: 0xC5D2FB],
            across: stops![0.0333: 0xCEDBFC, 0.1: 0xE0E8FE, 0.2333: 0xD2DEFC, 0.7667: 0xC3D2FC,
                0.9667: 0xB7C4F3],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0xA2B3E6, 0.1875: 0xEDFBFF, 0.5625: 0xD3E8FE, 0.8125: 0xCBDFFC,
                0.9375: 0x94A7DF],
            across: stops![0.0333: 0xB2C2EA, 0.1: 0xFEFFFF, 0.3: 0xEAF9FF, 0.8333: 0xD2E6FC,
                0.9: 0xCBDFFC, 0.9667: 0x94A5DF],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x8E94D9, 0.1875: 0x7191F1, 0.8125: 0x98A9F0, 0.9375: 0xB7C4F3],
            across: stops![0.0333: 0x9FA7DB, 0.1: 0x6A84F1, 0.3: 0x7994F1, 0.6333: 0x8A96EF,
                0.7667: 0x8A96EF, 0.9: 0x7C8DF1, 0.9667: 0xB7C4F3],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xE6, 0xE7, 0xDD),
            inner: Color::rgb(0xEA, 0xEB, 0xE2),
            down: stops![0.0625: 0xEBECE4, 0.1875: 0xF2F5EE, 0.9375: 0xEFEFEB],
            across: stops![0.0333: 0xF0EFEA, 0.1: 0xF6F7F4, 0.7667: 0xEEEFE8, 0.9667: 0xE5E5DC],
            ..Face::BLANK
        },
    },
    spin_down: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0xC8D4FD, 0.5625: 0xC8D4FD, 0.9375: 0xB7C4F3],
            across: stops![0.0333: 0xB5C5F5, 0.1: 0xC6D2FB, 0.4333: 0xBECDFB, 0.5: 0xB5CAFB,
                0.6333: 0xB4C9FB, 0.7: 0xC5D2FB, 0.8333: 0xB4C9FB, 0.9667: 0xB7C6F3],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0xA2B3E6, 0.1875: 0xEDFBFF, 0.5625: 0xDFF0FE, 0.6875: 0xCFE6FE,
                0.8125: 0xCBDFFC, 0.9375: 0x94A6DF],
            across: stops![0.0333: 0xB2C2EA, 0.1: 0xFEFFFF, 0.2333: 0xEDFBFF, 0.6333: 0xD7E9FC,
                0.7: 0xEDFBFF, 0.7667: 0xE9FBFF, 0.8333: 0xD2E6FC, 0.9: 0xCBDFFC, 0.9667: 0x94A6DF],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x8E94D9, 0.1875: 0x718FF1, 0.3125: 0x7799F1, 0.5625: 0x7A9BF1,
                0.6875: 0x93A3F0, 0.8125: 0x98A8EF, 0.9375: 0xB7C4F3],
            across: stops![0.0333: 0x9FA7DB, 0.1: 0x6A84F1, 0.3: 0x7994F1, 0.5667: 0x8A96EF,
                0.6333: 0x8A96EF, 0.7: 0x718FF1, 0.8333: 0x8295F0, 0.9: 0x7C8DF1, 0.9667: 0xB7C4F3],
            mark: Some(Color::rgb(0x4B, 0x5C, 0x82)),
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
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0x3D69F5, 0.119: 0x5C82F7, 0.2619: 0x688BF7,
                0.3095: 0x456FF6, 0.4524: 0x426EF6, 0.5: 0x4872F6, 0.5952: 0x3F6EF6,
                0.6429: 0x316EF6, 0.6905: 0x316EF6, 0.7857: 0x2064F5, 0.8333: 0x205DF2,
                0.881: 0x1D50DE, 0.9286: 0x123BBB, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0x416DF4, 0.119: 0x5179F6, 0.2619: 0x537AF7,
                0.5: 0x3866F5, 0.5476: 0x316FF7, 0.6905: 0x1C69F7, 0.7857: 0x1D5DF5,
                0.881: 0x1E54E4, 0.9286: 0x1841BA, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0x457AFF, 0.119: 0x6893FF, 0.1667: 0x6893FF,
                0.2143: 0x7AA0FF, 0.2619: 0x759BFF, 0.3095: 0x4F81FF, 0.3571: 0x4B81FF,
                0.5: 0x5588FF, 0.6429: 0x3F8BFF, 0.6905: 0x448BFF, 0.8333: 0x2D77FC,
                0.881: 0x2364EC, 0.9286: 0x184DC7, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0x487CFF, 0.1667: 0x608DFF, 0.2619: 0x5E8CFF,
                0.5: 0x4484FF, 0.5952: 0x3E9CFF, 0.6429: 0x369DFF, 0.7381: 0x2A7FFF,
                0.8333: 0x2D77FC, 0.881: 0x2969ED, 0.9286: 0x2051C7, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0238: 0xFFFFFF, 0.0714: 0x002E74, 0.119: 0x003892, 0.2143: 0x0042AC,
                0.4048: 0x0041AC, 0.7381: 0x004EB9, 0.9286: 0x0047B2, 0.9762: 0xFFFFFF],
            across: stops![0.0238: 0xFFFFFF, 0.0714: 0x002E74, 0.119: 0x003893, 0.1667: 0x003EA5,
                0.5: 0x0043AE, 0.6429: 0x0050BC, 0.9286: 0x0046B1, 0.9762: 0xFFFFFF],
            mark: Some(Color::rgb(0x74, 0x98, 0xD3)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0xBD, 0xCB, 0xF3),
            down: stops![0.0238: 0xBBC6ED, 0.0714: 0x5978E7, 0.119: 0x6883E7, 0.2619: 0x6D87E8,
                0.3095: 0x5E7BE9, 0.3571: 0x5B79E8, 0.5476: 0x5D7AE9, 0.8333: 0x4D77EC,
                0.9286: 0x4467D1, 0.9762: 0xBDC9F2],
            across: stops![0.0238: 0xBAC3ED, 0.0714: 0x5B79E9, 0.1667: 0x6681E9, 0.5: 0x5676E7,
                0.5952: 0x507BEC, 0.7857: 0x486FE7, 0.881: 0x4A67DF, 0.9286: 0x445CCD,
                0.9762: 0xB9BBEB],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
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
            rim: Color::rgb(0x77, 0x93, 0xAD),
            down: stops![ramps::TOOLBAR_BUTTON_CHECKED_DOWN; 0x7793AD, 0xFFFFFF, 0xFFFFFF,
                0x7793AD],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_ACROSS; 0x7793AD, 0xFFFFFF, 0xFFFFFF,
                0x7793AD],
            ..Face::BLANK
        },
        checked_hot: Face {
            rim: Color::rgb(0x77, 0x93, 0xAD),
            down: stops![0.0132: 0x7793AD, 0.0395: 0xFFFFFF, 0.9079: 0xFCFAF9, 0.9605: 0xE3DDD7,
                0.9868: 0x7793AD],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_HOT_ACROSS; 0x7793AD, 0xFFFEFE, 0xFEFDFD,
                0xF2F0EC, 0x7793AD],
            ..Face::BLANK
        },
    },
    toolbar_separator: RestFaces {
        normal: Face { rim: Color::rgb(0xC8, 0xC6, 0xAD), ..Face::BLANK },
    },
    rebar: RestFaces {
        normal: Face {
            rim: Color::rgb(0xCB, 0xC9, 0xB9),
            inner: Color::rgb(0xDE, 0xDD, 0xC6),
            down: stops![0.0385: 0xF0F1E7, 0.7308: 0xE9E9D8, 0.8846: 0xDEDDC8, 0.9615: 0xCBC9B9],
            across: stops![0.0016: 0xF0F3F1, 0.9922: 0xEDEBD5, 0.9984: 0xECE9CC],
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
            down: stops![0.025: 0xEAEBDA, 0.825: 0xEAEBDA, 0.975: 0xC9C6B6],
            across: stops![0.0278: 0xEAEBDA, 0.8611: 0xEAEBDA, 0.9167: 0xC5C4B0, 0.9722: 0xFFFFFF],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.025: 0xFAF9F5, 0.825: 0xFAF9F5, 0.875: 0xF3B200, 0.925: 0xF9CA49,
                0.975: 0xF8BC17],
            across: stops![0.0278: 0xFAF8F4, 0.9722: 0xFAF9F5],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xA2, 0xA3, 0x94),
            down: stops![0.025: 0xBFC0B6, 0.125: 0xDDDEDA, 0.925: 0xDDDEDA, 0.975: 0xA2A394],
            ..Face::BLANK
        },
    },
    header_filler: RestFaces {
        normal: Face {
            down: stops![0.025: 0xEDECD7, 0.825: 0xEDECD7, 0.975: 0xC9C6B6],
            ..Face::BLANK
        },
    },
    status_bar: RestFaces {
        normal: Face {
            down: stops![0.0217: 0x939182, 0.0652: 0xBDBCAE, 0.1522: 0xE7E6D3, 0.1957: 0xECEBD8,
                0.6739: 0xEAE9D5, 0.8043: 0xE6E4CF, 0.9348: 0xD8D6BE, 0.9783: 0xDEDDC8],
            across: stops![0.0074: 0xEEEFE7, 0.9926: 0xEBEAD1],
            ..Face::BLANK
        },
    },
    status_pane: RestFaces {
        normal: Face { across: stops![0.5: 0xC5C4B0, 0.8333: 0xFFFFFF], ..Face::BLANK },
    },
    task_pane: RestFaces {
        normal: Face {
            inner: Color::rgb(0x66, 0x7A, 0xDA),
            down: stops![ramps::TASK_PANE_NORMAL_DOWN; 0x779AE6, 0x5F6CD5],
            ..Face::BLANK
        },
    },
    task_group_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.1667: 0xFFFFFF],
            across: stops![0.0027: 0xFFFFFF, 0.4622: 0xFFFFFF, 0.9973: 0xC4CFF7],
            ..Face::BLANK
        },
    },
    task_group_body: RestFaces {
        normal: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            across: stops![ramps::TASK_GROUP_BODY_NORMAL_ACROSS; 0xFFFFFF, 0xD5DCF7, 0xFFFFFF],
            ..Face::BLANK
        },
    },
    task_collapse: Face {
        rim: Color::rgb(0xB2, 0xBB, 0xDF),
        inner: Color::rgb(0xE8, 0xED, 0xF9),
        halo: Some((Color::rgb(0x3A, 0x4C, 0x9C), 64)),
        mark: Some(Color::rgb(0x00, 0x38, 0xA6)),
        ..Face::BLANK
    },
    task_collapse_hot: Face {
        rim: Color::rgb(0xB2, 0xBB, 0xDF),
        inner: Color::rgb(0xE8, 0xED, 0xF9),
        halo: Some((Color::rgb(0x3A, 0x4C, 0x9C), 64)),
        mark: Some(Color::rgb(0x3D, 0x81, 0xFF)),
        ..Face::BLANK
    },
    explorer_bar_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0xAA, 0xA7, 0x96),
            across: stops![ramps::EXPLORER_BAR_HEADER_NORMAL_ACROSS; 0xF3F3F8, 0xEDEBD4],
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
        rim: [Color::rgb(0x1C, 0x2F, 0x6E), Color::rgb(0xC8, 0xD0, 0xE2)],
        rim_axis: DIAGONAL,
        shading: Shading::Lit,
        chevron: BOLD,
        states: [
            lit(
                [
                    Color::rgb(0x92, 0xD8, 0xF8),
                    Color::rgb(0x12, 0xA4, 0xF0),
                    Color::rgb(0x06, 0x70, 0xE8),
                ],
                Color::rgb(0xFF, 0xFF, 0xFF),
                Color::rgb(0xFF, 0xFF, 0xFF),
            ),
            lit(
                [
                    Color::rgb(0xC6, 0xE6, 0xF8),
                    Color::rgb(0x62, 0xBD, 0xF0),
                    Color::rgb(0x0E, 0x96, 0xE6),
                ],
                Color::rgb(0xFF, 0xFF, 0xFF),
                Color::rgb(0xFF, 0xFF, 0xFF),
            ),
            lit(
                [
                    Color::rgb(0x8A, 0xCB, 0xEC),
                    Color::rgb(0x04, 0x90, 0xD6),
                    Color::rgb(0x00, 0x4E, 0xC2),
                ],
                Color::rgb(0x6E, 0xCA, 0xF6),
                Color::rgb(0x6E, 0xCA, 0xF6),
            ),
        ],
    },
    start_menu: StartMenu {
        band: stops![0.0: 0x4D8FEA, 0.08: 0x3479E4, 0.5: 0x2163D8, 0.92: 0x1C57CC, 1.0: 0x1546AE],
        edge: Color::rgb(0x1F, 0x5C, 0xCB),
        accent: Color::rgb(0xF3, 0xA4, 0x4E),
        band_ink: Color::rgb(0xFF, 0xFF, 0xFF),
        band_shadow: Color::rgb(0x15, 0x3C, 0x8E),
        places: Color::rgb(0xD6, 0xE6, 0xFA),
        places_edge: Color::rgb(0x98, 0xBC, 0xEC),
        places_ink: Color::rgb(0x0C, 0x2A, 0x74),
        rule: Color::rgb(0xD6, 0xD3, 0xC6),
    },
    welcome_band: Color::rgb(0x0A, 0x30, 0x91),
    welcome_field: Color::rgb(0x31, 0x5D, 0xD0),
    welcome_glow: Color::rgb(0x2C, 0x6F, 0xE7),
    welcome_rule: Color::rgb(0xC9, 0xDC, 0xFA),
    welcome_text: Color::rgb(0xFF, 0xFF, 0xFF),
    welcome_tile_hot: Color::rgb(0x38, 0x70, 0xE0),
    welcome_tile_frame: Color::rgb(0xFF, 0xFF, 0xFF),
};
