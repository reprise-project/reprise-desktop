use super::*;
use crate::theme::Color;

pub const COBALT: Scheme = Scheme {
    name: "cobalt",
    system: System {
        active_title: Color::rgb(0x00, 0x33, 0x7C),
        gradient_active_title: Color::rgb(0x54, 0x8A, 0xDF),
        inactive_title: Color::rgb(0x71, 0x97, 0xC7),
        gradient_inactive_title: Color::rgb(0x8B, 0xAC, 0xD6),
        title_text: Color::rgb(0xFF, 0xFF, 0xFF),
        inactive_title_text: Color::rgb(0xFF, 0xFF, 0xFF),
        button_face: Color::rgb(0xEB, 0xE9, 0xED),
        button_hilight: Color::rgb(0xFF, 0xFF, 0xFF),
        button_light: Color::rgb(0xDC, 0xDF, 0xE4),
        button_shadow: Color::rgb(0xA7, 0xA6, 0xAA),
        button_dk_shadow: Color::rgb(0x85, 0x87, 0x8C),
        button_text: Color::rgb(0x00, 0x00, 0x00),
        background: Color::rgb(0x00, 0x00, 0x40),
        window: Color::rgb(0xFF, 0xFF, 0xFF),
        window_frame: Color::rgb(0x00, 0x00, 0x00),
        window_text: Color::rgb(0x00, 0x00, 0x00),
        hilight: Color::rgb(0x00, 0x33, 0x7C),
        hilight_text: Color::rgb(0xFF, 0xFF, 0xFF),
        gray_text: Color::rgb(0xA7, 0xA6, 0xAA),
        menu: Color::rgb(0xFF, 0xFF, 0xFF),
        menu_text: Color::rgb(0x00, 0x00, 0x00),
        desktop_text: Color::rgb(0xFF, 0xFF, 0xFF),
        info_bk: Color::rgb(0xFF, 0xFF, 0xE1),
        info_text: Color::rgb(0x00, 0x00, 0x00),
        menu_hilight: Color::rgb(0x00, 0x33, 0x7C),
        menu_bar: Color::rgb(0xEB, 0xE9, 0xED),
        hot_light: Color::rgb(0x00, 0x00, 0x37),
        menu_band: Color::rgb(0x00, 0x28, 0x5F),
        gradient_menu_band: Color::rgb(0x2E, 0x64, 0xC0),
        menu_band_top: Color::rgb(0x00, 0x0F, 0x26),
    },
    inks: Inks {
        title: Color::rgb(0xFF, 0xFF, 0xFF),
        title_inactive: Color::rgb(0xFF, 0xFF, 0xFF),
        title_shadow: Color::rgb(0x00, 0x08, 0x35),
        start_label: Color::rgb(0xFF, 0xFF, 0xFF),
        start_shadow: Color::rgb(0x28, 0x3C, 0x62),
        bar_text: Color::rgb(0x00, 0x00, 0x00),
        task_normal: Color::rgb(0xFF, 0xFF, 0xFF),
        task_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_checked: Color::rgb(0xFF, 0xFF, 0xFF),
        task_checked_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_pressed: Color::rgb(0xFF, 0xFF, 0xFF),
        greyed_label: Color::rgb(0xA7, 0xA6, 0xAA),
        group_label: Color::rgb(0x00, 0x33, 0x7C),
        calendar_letters: Color::rgb(0x00, 0x20, 0x5A),
        toolbar_pressed: Color::rgb(0x00, 0x00, 0x00),
        toolbar_disabled: Color::rgb(0xA7, 0xA6, 0xAA),
        toolbar_drop_disabled: Color::rgb(0xC9, 0xC9, 0xC2),
        rebar_label: Color::rgb(0x00, 0x00, 0x00),
        task_title: Color::rgb(0xD9, 0xE1, 0xF6),
        task_title_hot: Color::rgb(0xFF, 0xFF, 0xFF),
        task_link: Color::rgb(0x00, 0x0B, 0x35),
        task_link_hot: Color::rgb(0x00, 0x3F, 0x96),
        track_tick: Color::rgb(0xA1, 0xA1, 0x92),
        workspace: Color::rgb(0xA7, 0xA6, 0xAA),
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
        start_right: 22,
        task_height: 25,
        task_left: 13,
        task_right: 12,
        tray_edge: 3,
        dialog_drop: DialogDrop { left: 2, right: 1, bottom: 1, caption: 11 },
        radii: Radii { caption: 7.5, tab_item: 3.0, task_group_header: 1.5 },
    },
    caption: FrameFaces {
        normal: Face {
            rim: Color::rgb(0x00, 0x29, 0x6A),
            inner: Color::rgb(0x00, 0x2F, 0x75),
            down: stops![0.0167: 0x00296A, 0.05: 0x81A9E7, 0.0833: 0x719FE6, 0.3833: 0x3C7ADB,
                0.4833: 0x2567CB, 0.5167: 0x0451B6, 0.8833: 0x013175, 0.95: 0x002F75,
                0.9833: 0x002057],
            across: stops![0.0075: 0x033A86, 0.0224: 0x709ADB, 0.0373: 0x1356B7, 0.0522: 0x0A4EAD,
                0.9478: 0x0A4EAD, 0.9627: 0x1557B7, 0.9776: 0x709ADB, 0.9925: 0x033A86],
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x3B, 0x6D, 0xAA),
            inner: Color::rgb(0x9B, 0xB7, 0xDD),
            down: stops![0.0167: 0x3B6DAA, 0.05: 0x88A9D4, 0.0833: 0x426CA1, 0.5167: 0x5E87BC,
                0.55: 0x7197C7, 0.65: 0x7EA3D3, 0.9167: 0x9BB7DD, 0.95: 0x9BB7DD, 0.9833: 0x769ED0],
            across: stops![0.0075: 0x4B7CBA, 0.0224: 0x89A9D2, 0.0373: 0x769CCC, 0.097: 0x678EC1,
                0.903: 0x678EC1, 0.9627: 0x769CCC, 0.9776: 0x89A9D2, 0.9925: 0x4B7CBA],
            ..Face::BLANK
        },
    },
    max_caption: FrameFaces {
        normal: Face {
            down: stops![0.0192: 0x00296A, 0.0577: 0x81A9E7, 0.0962: 0x719FE6, 0.3269: 0x4B83DA,
                0.3654: 0x2E6DCF, 0.4038: 0x2567CB, 0.4423: 0x0451B6, 0.8654: 0x013175,
                0.9423: 0x002F75, 0.9808: 0x002057],
            across: stops![0.0075: 0x064AA7],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.0192: 0x3B6DAA, 0.0577: 0x88A9D4, 0.0962: 0x426CA1, 0.3269: 0x4F78AD,
                0.3654: 0x5A83B7, 0.4423: 0x5E87BC, 0.4808: 0x7197C7, 0.5962: 0x7EA3D3,
                0.9038: 0x9BB7DD, 0.9423: 0x9BB7DD, 0.9808: 0x769ED0],
            across: stops![0.0075: 0x759BCB],
            ..Face::BLANK
        },
    },
    frame_left: FrameFaces {
        normal: Face {
            across: stops![ramps::FRAME_LEFT_NORMAL_ACROSS; 0x033A86, 0x638DCE, 0x2960B3, 0x002057],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0x6091CE, 0.375: 0x9EBADE, 0.625: 0x8FB3E1, 0.875: 0x6898D6],
            ..Face::BLANK
        },
    },
    frame_right: FrameFaces {
        normal: Face {
            across: stops![0.125: 0x002057, 0.375: 0x2960B3, 0.625: 0x638DCE, 0.875: 0x033A86],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0x6898D6, 0.375: 0x8FB3E1, 0.625: 0x9EBADE, 0.875: 0x6091CE],
            ..Face::BLANK
        },
    },
    frame_bottom: FrameFaces {
        normal: Face {
            down: stops![0.125: 0x002057, 0.375: 0x2960B3, 0.625: 0x638DCE, 0.875: 0x033A86],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.125: 0x6898D6, 0.375: 0x8FB3E1, 0.625: 0x9EBADE, 0.875: 0x6091CE],
            ..Face::BLANK
        },
    },
    min_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x06, 0x49, 0xA3),
            down: stops![0.0238: 0x0649A3, 0.0714: 0x82A5DC, 0.119: 0x6491D7, 0.4048: 0x3B75D0,
                0.4524: 0x175EC5, 0.5476: 0x084EAE, 0.6429: 0x014CAF, 0.8333: 0x3162AE,
                0.9286: 0x97B1DA, 0.9762: 0x012E6E],
            across: stops![0.0238: 0x023B8B, 0.0714: 0x5D86C6, 0.119: 0x2863BC, 0.2143: 0x2764C0,
                0.2619: 0x4076CB, 0.5476: 0x4076CB, 0.5952: 0x2764C0, 0.881: 0x2A63BC,
                0.9286: 0x5D86C6, 0.9762: 0x033C8C],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x00, 0x2C, 0x6F),
            down: stops![0.0238: 0x002C6F, 0.0714: 0x7498D1, 0.119: 0x4A71AE, 0.1667: 0x5685CF,
                0.2619: 0x3F7CDC, 0.4048: 0x1061D1, 0.4524: 0x0045A3, 0.5952: 0x0249A8,
                0.6429: 0x06459C, 0.7381: 0x064AA6, 0.7857: 0x0050B9, 0.8333: 0x03459F,
                0.881: 0x0045A1, 0.9286: 0x6E90C5, 0.9762: 0x002056],
            across: stops![0.0238: 0x002965, 0.0714: 0x134DA2, 0.119: 0x043D8C, 0.1667: 0x0046A3,
                0.2619: 0x0E58C0, 0.5476: 0x0057C8, 0.5952: 0x004FB6, 0.7381: 0x004FB6,
                0.881: 0x064193, 0.9286: 0x1952A7, 0.9762: 0x00286A],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x00, 0x12, 0x3E),
            down: stops![0.0238: 0x000030, 0.0714: 0x012861, 0.119: 0x1F498A, 0.2619: 0x023174,
                0.4048: 0x00225C, 0.4524: 0x001440, 0.8333: 0x001241, 0.881: 0x001748,
                0.9286: 0x144C9F, 0.9762: 0x002056],
            across: stops![0.0238: 0x00123E, 0.0714: 0x002662, 0.119: 0x001E54, 0.1667: 0x001748,
                0.2143: 0x001748, 0.2619: 0x002057, 0.5476: 0x002057, 0.5952: 0x001748,
                0.8333: 0x001748, 0.9286: 0x002662, 0.9762: 0x000A35],
            mark: Some(Color::rgb(0x50, 0x7D, 0xC3)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x3B, 0x6D, 0xAA),
            down: stops![0.0238: 0x294F7F, 0.0714: 0xAFC3DD, 0.1667: 0x5C82B3, 0.3571: 0x4071AF,
                0.4524: 0x3E72B4, 0.5476: 0x4E82C3, 0.5952: 0x6794CE, 0.881: 0x87AAD7,
                0.9286: 0x9FBADD, 0.9762: 0x3B6DAA],
            across: stops![0.0238: 0x3A6397, 0.0714: 0x80A0C9, 0.119: 0x5585C1, 0.2143: 0x5785BF,
                0.2619: 0x517EB7, 0.5476: 0x517EB7, 0.5952: 0x5785BF, 0.881: 0x5685C1,
                0.9286: 0x80A0C9, 0.9762: 0x3D6598],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    close_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x06, 0x49, 0xA3),
            down: stops![0.0238: 0x0649A3, 0.0714: 0xE6A99C, 0.119: 0xD48F80, 0.2143: 0xDB8673,
                0.2619: 0xCC8876, 0.3095: 0xD87F71, 0.4048: 0xD97767, 0.4524: 0xC95138,
                0.5: 0xC55036, 0.5952: 0xD44F32, 0.6905: 0xDF624C, 0.7381: 0xDA755D,
                0.7857: 0xE98668, 0.881: 0xEAA492, 0.9286: 0xEDC3B7, 0.9762: 0x012E6E],
            across: stops![0.0238: 0x023B8B, 0.0714: 0xE19A93, 0.119: 0xDD7A64, 0.1667: 0xE27762,
                0.2619: 0xCE7F7A, 0.3095: 0xCF887E, 0.5: 0xD38475, 0.5952: 0xD9867A,
                0.6905: 0xD98576, 0.7381: 0xCF7F6E, 0.8333: 0xE27762, 0.881: 0xDE7A64,
                0.9286: 0xE49890, 0.9762: 0x033C8C],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x06, 0x49, 0xA3),
            down: stops![0.0238: 0x0649A3, 0.0714: 0xDF918A, 0.119: 0xCE7675, 0.2143: 0xCF7364,
                0.3095: 0xCB736D, 0.3571: 0xC76451, 0.4048: 0xC75F4C, 0.4524: 0xB73925,
                0.5952: 0xC03721, 0.6429: 0xCC4029, 0.6905: 0xD35B48, 0.7857: 0xE46D58,
                0.881: 0xE38C81, 0.9286: 0xE8AAA5, 0.9762: 0x012E6E],
            across: stops![0.0238: 0x023B8B, 0.0714: 0xD7837D, 0.119: 0xC85136, 0.1667: 0xCF4F35,
                0.2143: 0xC3583F, 0.2619: 0xB76356, 0.4048: 0xCE7D71, 0.5476: 0xD68678,
                0.6905: 0xD07364, 0.7381: 0xBE6953, 0.8333: 0xD0543A, 0.881: 0xC85136,
                0.9286: 0xD9837B, 0.9762: 0x033C8C],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x00, 0x12, 0x3E),
            down: stops![0.0238: 0x000030, 0.0714: 0xB95050, 0.119: 0xDD7676, 0.2143: 0xCA6161,
                0.3571: 0xBE5656, 0.4048: 0xB24949, 0.4524: 0x9A3131, 0.8333: 0x993131,
                0.881: 0xA13939, 0.9286: 0xE98182, 0.9762: 0x002056],
            across: stops![0.0238: 0x00123E, 0.0714: 0xB8505A, 0.119: 0x9D4749, 0.1667: 0x9D3949,
                0.2143: 0x9D3949, 0.2619: 0xA1494C, 0.3095: 0x9D3949, 0.3571: 0x9D394F,
                0.4048: 0xA14950, 0.4524: 0xAD4C53, 0.5476: 0xAD4C53, 0.5952: 0xA14950,
                0.6429: 0x9D394F, 0.6905: 0x9D3949, 0.7381: 0xA1494F, 0.7857: 0x9D3949,
                0.8333: 0x9D3949, 0.881: 0x9D4449, 0.9286: 0xB8505A, 0.9762: 0x000A35],
            mark: Some(Color::rgb(0xDD, 0x98, 0x87)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x3B, 0x6D, 0xAA),
            down: stops![0.0238: 0x294F7F, 0.0714: 0xAFC3DD, 0.1667: 0x5C82B3, 0.3571: 0x4071AF,
                0.4524: 0x3E72B4, 0.5476: 0x4E82C3, 0.5952: 0x6794CE, 0.881: 0x87AAD7,
                0.9286: 0x9FBADD, 0.9762: 0x3B6DAA],
            across: stops![0.0238: 0x3A6397, 0.0714: 0x80A0C9, 0.119: 0x5585C1, 0.3571: 0x5785BF,
                0.4048: 0x779AC7, 0.5: 0x6B94C9, 0.5952: 0x779AC7, 0.6429: 0x5785BF,
                0.881: 0x5685C1, 0.9286: 0x80A0C9, 0.9762: 0x3D6598],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    taskbar: RestFaces {
        normal: Face {
            down: stops![0.0167: 0x5080C1, 0.05: 0xA1BADC, 0.0833: 0x9AB6DD, 0.15: 0x99B6DD,
                0.45: 0x79A2D9, 0.5167: 0x79A2D9, 0.55: 0x6896D3, 0.75: 0x5A89C8, 0.95: 0x5484C3,
                0.9833: 0x507AB2],
            ..Face::BLANK
        },
    },
    start_button: LitFaces {
        normal: Face {
            rim: Color::rgb(0x59, 0x62, 0x6C),
            inner: Color::rgb(0xED, 0xF6, 0xF1),
            down: stops![0.0167: 0x59626C, 0.05: 0xEDF6F1, 0.1167: 0xA9B9C9, 0.15: 0xA7B8C8,
                0.2833: 0x8EA6BE, 0.5167: 0x819AB3, 0.55: 0x68839E, 0.6167: 0x6A85A0,
                0.7167: 0x7795B2, 0.8167: 0x89A7C5, 0.9167: 0x91B0CE, 0.95: 0x93B2D0,
                0.9833: 0x91B0CE],
            across: stops![0.0051: 0x819BB4, 0.0859: 0x86A2BD, 0.8838: 0x86A2BD, 0.9343: 0x829DB7,
                0.9444: 0x7F99B2, 0.9646: 0x748AA0, 0.9747: 0x76889A, 0.9848: 0x87909A,
                0.9949: 0x707E8C],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x59, 0x62, 0x6C),
            down: stops![0.0167: 0x59626C, 0.05: 0xEDF6F1, 0.1167: 0xACBBCB, 0.1833: 0xA9BACA,
                0.2833: 0x96AEC5, 0.3167: 0x93ACC3, 0.5167: 0x9FBAD5, 0.55: 0x96B5D3,
                0.65: 0xA4C3E2, 0.7167: 0xA9C8E7, 0.75: 0xAACAE9, 0.8167: 0xACCBEA,
                0.9167: 0xA5C5E3, 0.95: 0xA3C2E1, 0.9833: 0x9EBDDB],
            across: stops![0.0051: 0x839DB6, 0.0152: 0x849EB7, 0.0253: 0x8EA7C0, 0.0556: 0x8DAAC6,
                0.096: 0x92B0CD, 0.1061: 0x9DBCDA, 0.7727: 0x9DBCDA, 0.7929: 0x96B3D0,
                0.904: 0x91AFCC, 0.9343: 0x8BA6C1, 0.9444: 0x89A3BC, 0.9545: 0x8BA2B8,
                0.9646: 0x879FB7, 0.9747: 0x8E9DAC, 0.9848: 0x589F95, 0.9949: 0x718190],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x41, 0x47, 0x4C),
            down: stops![0.0167: 0x41474C, 0.05: 0x4C5F71, 0.0833: 0x7F94A8, 0.15: 0x768A9E,
                0.2833: 0x5E758C, 0.5167: 0x52677C, 0.55: 0x3E5062, 0.7833: 0x3D4F61,
                0.8833: 0x475C70, 0.95: 0x59728B, 0.9833: 0x5C7690],
            across: stops![0.0051: 0x53697E, 0.9343: 0x546A7F, 0.9646: 0x4F6376, 0.9747: 0x53616F,
                0.9848: 0x54606C, 0.9949: 0x6C7681],
            ..Face::BLANK
        },
    },
    task_button: TaskButtonFaces {
        normal: Face {
            down: stops![0.02: 0x9AB6DD, 0.06: 0x85A2C8, 0.1: 0x9FB9DB, 0.14: 0x98B5DD,
                0.22: 0x90B1DC, 0.38: 0x7EA6DC, 0.46: 0x7EA6DC, 0.5: 0x7AA2D9, 0.54: 0x6B98D4,
                0.58: 0x6695D3, 0.9: 0x5383C3, 0.94: 0x507AB3, 0.98: 0x4C71A2],
            across: stops![0.0192: 0x79A2D9, 0.0577: 0x658CC1, 0.0962: 0x7EA1D1, 0.9038: 0x7EA1D1,
                0.9423: 0x658CC1, 0.9808: 0x7AA2D9],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.02: 0x9AB6DD, 0.06: 0x6593D0, 0.1: 0x84A9DB, 0.14: 0x7CA4DA,
                0.34: 0x6095DC, 0.38: 0x5C91D8, 0.46: 0x5C91D8, 0.5: 0x598DD2, 0.54: 0x4C82CA,
                0.58: 0x487FC7, 0.66: 0x487ABD, 0.9: 0x3E6FAE, 0.94: 0x4069A0, 0.98: 0x3C6294],
            across: stops![0.0192: 0x79A2D9, 0.0577: 0x437BC4, 0.0962: 0x598DD2, 0.9038: 0x598DD2,
                0.9423: 0x437BC4, 0.9808: 0x7AA2D9],
            ..Face::BLANK
        },
        checked: Face {
            down: stops![0.02: 0x9AB6DD, 0.06: 0x39557A, 0.1: 0x657FA1, 0.14: 0x7591B7,
                0.3: 0x6085B6, 0.38: 0x597FB1, 0.46: 0x597FB1, 0.5: 0x567CAE, 0.54: 0x4C71A3,
                0.86: 0x4970A4, 0.94: 0x5578A7, 0.98: 0xA1ACBA],
            across: stops![0.0192: 0x79A2D9, 0.0577: 0x466998, 0.0962: 0x5377A8, 0.1346: 0x5B7BA5,
                0.8654: 0x5B7BA5, 0.9038: 0x5377A8, 0.9423: 0x466998, 0.9808: 0x7AA2D9],
            ..Face::BLANK
        },
        checked_hot: Face {
            down: stops![0.02: 0x9AB6DD, 0.06: 0x365A8A, 0.1: 0x7094C4, 0.14: 0x96AFD0,
                0.3: 0x7EA9E2, 0.38: 0x71A3E6, 0.46: 0x71A3E6, 0.5: 0x689FE9, 0.54: 0x4A8FE8,
                0.62: 0x4B91EC, 0.78: 0x488EE9, 0.86: 0x4689E1, 0.9: 0x5591E0, 0.94: 0x5B92DB,
                0.98: 0xD8DEE5],
            across: stops![0.0192: 0x79A2D9, 0.0577: 0x466DA0, 0.0962: 0x537BB1, 0.1731: 0x5C84BB,
                0.3654: 0x5A91DB, 0.5192: 0x5B96E4, 0.6731: 0x5A91DB, 0.8269: 0x5B87C2,
                0.9038: 0x537DB6, 0.9423: 0x466EA4, 0.9808: 0x7AA2D9],
            ..Face::BLANK
        },
    },
    tray_area: RestFaces {
        normal: Face {
            down: stops![0.0167: 0x73859E, 0.05: 0xFBFDFF, 0.4167: 0xB9C6D6, 0.5167: 0xB5C3D6,
                0.55: 0xA9BCD5, 0.5833: 0xA3B7D3, 0.8167: 0x8AA6CD, 0.95: 0x759ACC,
                0.9833: 0x8AA3C4],
            across: stops![0.125: 0xB5C3D6, 0.375: 0xAFBFD5, 0.875: 0xAFBFD5],
            ..Face::BLANK
        },
    },
    push_button: PushButtonFaces {
        normal: Face {
            halo: Some((Color::rgb(0xE7, 0xE4, 0xDC), 115)),
            down: stops![0.0652: 0x2B4F82, 0.1087: 0xD5DEEC, 0.1522: 0xF9FDFF, 0.1957: 0xF3F8FF,
                0.2391: 0xFDFEFE, 0.5435: 0xE3EBF3, 0.6304: 0xC7D5E7, 0.8478: 0xA6B8CF,
                0.8913: 0x90A8CD, 0.9348: 0x2D5082],
            across: stops![0.02: 0x2D5082, 0.0333: 0xBCCBE2, 0.0467: 0xEFF2F8, 0.9533: 0xEFF2F8,
                0.9667: 0xBCCBE2, 0.98: 0x2D5082],
            ..Face::BLANK
        },
        hot: Face {
            halo: Some((Color::rgb(0xE7, 0xE4, 0xDC), 115)),
            down: stops![0.0652: 0x2B4F82, 0.1087: 0xF5E8A1, 0.1522: 0xEFCF86, 0.1957: 0xFDFEFE,
                0.5: 0xE9F1F5, 0.5435: 0xE3EBF3, 0.6304: 0xC7D5E7, 0.8043: 0xABBDD3,
                0.8478: 0xF1B860, 0.8913: 0xDA7926, 0.9348: 0x2D5082],
            across: stops![0.02: 0x2D5082, 0.0333: 0xEAB96D, 0.0467: 0xF1D78F, 0.06: 0xEBF2F6,
                0.94: 0xEBF2F6, 0.9533: 0xF1D78F, 0.9667: 0xE9BA6E, 0.98: 0x2D5082],
            ..Face::BLANK
        },
        pressed: Face {
            halo: Some((Color::rgb(0xF8, 0xFB, 0xFF), 115)),
            down: stops![0.0652: 0x2B4F82, 0.1087: 0xD5DEEC, 0.1522: 0x7792BA, 0.1957: 0xA6B8CF,
                0.413: 0xC7D5E7, 0.5: 0xE3EBF3, 0.8043: 0xFDFEFE, 0.8478: 0xF3F8FF,
                0.8913: 0xF9FDFF, 0.9348: 0x2D5082],
            across: stops![0.02: 0x2D5082, 0.0333: 0x7792BA, 0.0467: 0xD9E3EF, 0.9533: 0xD9E3EF,
                0.9667: 0x7791B9, 0.98: 0x2D5082],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xC6, 0xC5, 0xC9),
            down: stops![0.0652: 0xC6C5C9, 0.1087: 0xFFFFFF, 0.8913: 0xFFFFFF, 0.9348: 0xC6C5C9],
            across: stops![0.02: 0xC6C5C9, 0.0333: 0xFFFFFF, 0.9667: 0xFFFFFF, 0.98: 0xC6C5C9],
            ..Face::BLANK
        },
        default: Face {
            halo: Some((Color::rgb(0xE7, 0xE4, 0xDC), 115)),
            down: stops![0.0652: 0x2D56B0, 0.1087: 0x8BC0EA, 0.1522: 0xA3B9E0, 0.1957: 0xF3F8FF,
                0.2391: 0xFDFEFE, 0.5435: 0xE3EBF3, 0.587: 0xD0DCEB, 0.8043: 0xABBDD3,
                0.8478: 0x5E81BC, 0.8913: 0x3F6DB1, 0.9348: 0x2D56B0],
            across: stops![0.02: 0x2D56B0, 0.0333: 0x6798D3, 0.0467: 0x88A3CF, 0.06: 0xEBF2F6,
                0.94: 0xEBF2F6, 0.9533: 0x88A3CF, 0.9667: 0x6798D3, 0.98: 0x2D56B0],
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
            mark: Some(Color::rgb(0x4A, 0x7E, 0xD6)),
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
            mark: Some(Color::rgb(0x3C, 0x69, 0xB3)),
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
            mark: Some(Color::rgb(0x7F, 0xA5, 0xE4)),
            ..Face::BLANK
        },
        hot_mixed: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_HOT_MIXED_DOWN; 0x1C5180, 0xFDD684, 0xFCD380, 0xE7E7E3,
                0xE7E7E3, 0xF9BB4E, 0xF9B948, 0x1C5180],
            mark: Some(Color::rgb(0x4A, 0x7E, 0xD6)),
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
            mark: Some(Color::rgb(0x68, 0x9E, 0xF8)),
            ..Face::BLANK
        },
        hot_checked: Face {
            rim: Color::rgb(0x17, 0x4E, 0x7D),
            down: stops![0.0385: 0x1E5382, 0.1154: 0x708883, 0.1923: 0xFCD084, 0.2692: 0xF6D198,
                0.3462: 0xF2DF9C, 0.4231: 0xF1D99C, 0.5: 0xF1EBD4, 0.5769: 0xF1D797,
                0.7308: 0xF5C271, 0.8077: 0xF9B94E, 0.8846: 0x6F7A66, 0.9615: 0x1E5581],
            mark: Some(Color::rgb(0x67, 0x9E, 0xF8)),
            ..Face::BLANK
        },
        pressed_checked: Face {
            rim: Color::rgb(0x17, 0x4E, 0x7D),
            down: stops![ramps::RADIO_PRESSED_CHECKED_DOWN; 0x1E5382, 0x5C7D96, 0xB7B7B1, 0xD2D1C5,
                0xDFDDCF, 0x6B8BA3, 0x1E5581],
            mark: Some(Color::rgb(0x63, 0x98, 0xEF)),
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
            down: stops![0.0294: 0xA5B9D1, 0.0882: 0xFFFFFF, 0.1471: 0xFFFFFF, 0.2059: 0xFBFCFF,
                0.3824: 0xD3E7FF, 0.5588: 0xBDD1E9, 0.8529: 0xBCD0E8, 0.9118: 0xCADEF6,
                0.9706: 0x8EA2BA],
            across: stops![0.0294: 0xE1EEFF, 0.0882: 0x8599B1, 0.1471: 0xFFFFFF, 0.9118: 0xFFFFFF,
                0.9706: 0x8599B1],
            mark: Some(Color::rgb(0x5B, 0x64, 0x73)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0x52667E, 0.0882: 0xFFFFFF, 0.3824: 0xF9FBFF, 0.5: 0xD3E7FF,
                0.6176: 0xC3D7EF, 0.8529: 0xC1D5ED, 0.9118: 0xCADEF6, 0.9706: 0x52667E],
            across: stops![0.0294: 0xE1EEFF, 0.0882: 0x52667E, 0.1471: 0xFFFFFF, 0.9118: 0xFFFFFF,
                0.9706: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0x52667E, 0.0882: 0xF2F7FF, 0.1471: 0xB3C7DF, 0.2647: 0xD2E6FE,
                0.3824: 0xFFFFFF, 0.8529: 0xFFFFFF, 0.9118: 0xA0B4CC, 0.9706: 0x52667E],
            across: stops![0.0294: 0xE1EEFF, 0.0882: 0x52667E, 0.1471: 0xFFFFFF, 0.2059: 0xC3D7EF,
                0.8529: 0xC3D7EF, 0.9118: 0xFFFFFF, 0.9706: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xE1, 0xEE, 0xFF),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0294: 0xFFFFFF, 0.0882: 0xE7F1FF, 0.1471: 0xF2F7FF, 0.3235: 0xE7F1FF,
                0.7353: 0xDFEDFF, 0.8529: 0xD3E7FF, 0.9118: 0xFFFFFF, 0.9706: 0xB9CDE5],
            across: stops![0.0294: 0xE1EEFF, 0.0882: 0xFFFFFF, 0.1471: 0xE2EFFF, 0.2059: 0xEFF6FF,
                0.2647: 0xEEF5FF, 0.7941: 0xDFEDFF, 0.8529: 0xD5E7FF, 0.9118: 0xFFFFFF,
                0.9706: 0xC5D9F1],
            ..Face::BLANK
        },
    },
    scroll_arrow_left: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xE1EEFF, 0.0882: 0xA4B8D0, 0.1471: 0xFFFFFF, 0.2059: 0xFFFFFF,
                0.2647: 0xFBFCFF, 0.4412: 0xD3E7FF, 0.6176: 0xBDD1E9, 0.8529: 0xBCD0E8,
                0.9118: 0xCADEF6, 0.9706: 0x8EA2BA],
            across: stops![0.0294: 0x8599B1, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x8599B1],
            mark: Some(Color::rgb(0x5B, 0x64, 0x73)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xE1EEFF, 0.0882: 0x52667E, 0.1471: 0xFFFFFF, 0.4412: 0xF9FBFF,
                0.5588: 0xD3E7FF, 0.6765: 0xC3D7EF, 0.8529: 0xC1D5ED, 0.9118: 0xCADEF6,
                0.9706: 0x52667E],
            across: stops![0.0294: 0x52667E, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xE1EEFF, 0.0882: 0x52667E, 0.1471: 0xF2F7FF, 0.2059: 0xB3C7DF,
                0.3235: 0xCEE2FA, 0.4412: 0xFCFDFF, 0.8529: 0xFFFFFF, 0.9118: 0xA0B4CC,
                0.9706: 0x52667E],
            across: stops![0.0294: 0x52667E, 0.0882: 0xFFFFFF, 0.1471: 0xB3C7DF, 0.8529: 0xB3C7DF,
                0.9118: 0xFFFFFF, 0.9706: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xE1, 0xEE, 0xFF),
            inner: Color::rgb(0xFF, 0xFF, 0xFF),
            down: stops![0.0294: 0xE1EEFF, 0.0882: 0xFFFFFF, 0.1471: 0xE2EFFF, 0.2059: 0xEFF6FF,
                0.2647: 0xEEF5FF, 0.7353: 0xE1EEFF, 0.8529: 0xD5E7FF, 0.9118: 0xFFFFFF,
                0.9706: 0xB6CAE2],
            across: stops![0.0294: 0xFFFFFF, 0.0882: 0xE7F1FF, 0.1471: 0xF2F7FF, 0.7353: 0xE2EFFF,
                0.8529: 0xD5E7FF, 0.9118: 0xFFFFFF, 0.9706: 0xCDE1F9],
            ..Face::BLANK
        },
    },
    scroll_thumb_v: LitGreyedFaces {
        normal: Face {
            down: stops![0.0227: 0xA7BBD3, 0.0682: 0xFFFFFF, 0.1136: 0xDDECFF, 0.8864: 0xDCEBFF,
                0.9318: 0xC1D5ED, 0.9773: 0x8EA2BA],
            across: stops![0.0294: 0xE1EEFF, 0.0882: 0x8599B1, 0.1471: 0xFFFFFF, 0.2647: 0xE2EFFF,
                0.4412: 0xDCEBFF, 0.5: 0xD2E6FE, 0.7941: 0xBDD1E9, 0.8529: 0xBED2EA,
                0.9118: 0xFFFFFF, 0.9706: 0x8599B1],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0227: 0x52667E, 0.0682: 0xFFFFFF, 0.1136: 0xE2EFFF, 0.8864: 0xE4EFFF,
                0.9318: 0xC4D8F0, 0.9773: 0x52667E],
            across: stops![0.0294: 0xE4EFFF, 0.0882: 0x52667E, 0.1471: 0xFFFFFF, 0.2059: 0xFEFEFF,
                0.2647: 0xEFF6FF, 0.5: 0xD7E8FF, 0.7941: 0xBBCFE7, 0.8529: 0xBDD1E9,
                0.9118: 0xFFFFFF, 0.9706: 0x52667E],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0227: 0x364A62, 0.0682: 0xFFFFFF, 0.1136: 0xC4D8F0, 0.8864: 0xC4D8F0,
                0.9318: 0xA0B4CC, 0.9773: 0x364A62],
            across: stops![0.0294: 0xE1EEFF, 0.0882: 0x364A62, 0.1471: 0xFFFFFF, 0.2059: 0xB7CBE3,
                0.4412: 0xC4D8F0, 0.5588: 0xDFEDFF, 0.6176: 0xDFEDFF, 0.7941: 0xFCFDFF,
                0.9118: 0xFFFFFF, 0.9706: 0x364A62],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xDF, 0xED, 0xFF),
            down: stops![0.0227: 0xFFFFFF, 0.0682: 0xDAEAFF, 0.1136: 0xE9F2FF, 0.8409: 0xE4EFFF,
                0.8864: 0xD2E6FE, 0.9318: 0xFFFFFF, 0.9773: 0xADC1D9],
            across: stops![0.0294: 0xDFEDFF, 0.0882: 0xFFFFFF, 0.1471: 0xD4E7FF, 0.2059: 0xE5F0FF,
                0.3235: 0xE5F0FF, 0.6176: 0xE1EEFF, 0.8529: 0xD2E6FE, 0.9118: 0xFFFFFF,
                0.9706: 0xB6CAE2],
            ..Face::BLANK
        },
    },
    scroll_thumb_h: LitGreyedFaces {
        normal: Face {
            down: stops![0.0294: 0xDFEDFF, 0.0882: 0xA7BBD3, 0.1471: 0xFFFFFF, 0.2647: 0xE2EFFF,
                0.4412: 0xDCEBFF, 0.5: 0xD2E6FE, 0.7353: 0xBFD3EB, 0.8529: 0xBED2EA,
                0.9118: 0xB8CCE4, 0.9706: 0x8EA2BA],
            across: stops![0.0227: 0x8599B1, 0.0682: 0xFFFFFF, 0.1136: 0xDDECFF, 0.1591: 0xDCEBFF,
                0.8864: 0xDCEBFF, 0.9318: 0xFFFFFF, 0.9773: 0x8599B1],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0294: 0xDFEDFF, 0.0882: 0x52667E, 0.1471: 0xFFFFFF, 0.2059: 0xFEFEFF,
                0.2647: 0xEFF6FF, 0.5: 0xD7E8FF, 0.7353: 0xBED2EA, 0.9118: 0xB5C9E1,
                0.9706: 0x52667E],
            across: stops![0.0227: 0x52667E, 0.0682: 0xFFFFFF, 0.1136: 0xE4EFFF, 0.1591: 0xE2EFFF,
                0.8864: 0xE2EFFF, 0.9318: 0xFFFFFF, 0.9773: 0x52667E],
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0294: 0xDFEDFF, 0.0882: 0x364A62, 0.1471: 0xF2F7FF, 0.2059: 0xB7CBE3,
                0.4412: 0xC4D8F0, 0.5588: 0xDFEDFF, 0.6176: 0xDFEDFF, 0.8529: 0xFFFFFF,
                0.9118: 0xA0B4CC, 0.9706: 0x364A62],
            across: stops![0.0227: 0x364A62, 0.0682: 0xFFFFFF, 0.1136: 0xC4D8F0, 0.8864: 0xC4D8F0,
                0.9318: 0xFFFFFF, 0.9773: 0x364A62],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xDF, 0xED, 0xFF),
            down: stops![0.0294: 0xDFEDFF, 0.0882: 0xFFFFFF, 0.1471: 0xD4E7FF, 0.2059: 0xE5F0FF,
                0.3235: 0xE5F0FF, 0.6176: 0xE1EEFF, 0.8529: 0xD2E6FE, 0.9118: 0xFFFFFF,
                0.9706: 0xB6CAE2],
            across: stops![0.0227: 0xFFFFFF, 0.0682: 0xDAEAFF, 0.1136: 0xE9F2FF, 0.8409: 0xE4EFFF,
                0.8864: 0xD2E6FE, 0.9318: 0xFFFFFF, 0.9773: 0xADC1D9],
            ..Face::BLANK
        },
    },
    scroll_grip_v: ScrollGripFaces {
        normal: Face { down: stops![0.0625: 0xFFFFFF, 0.1875: 0x8397AF], ..Face::BLANK },
        hot: Face { down: stops![0.0625: 0xFFFFFF, 0.1875: 0x8397AF], ..Face::BLANK },
        disabled: None,
    },
    scroll_track_v: ScrollTrackFaces {
        normal: Face {
            across: stops![0.0294: 0xD8E9FF, 0.0882: 0xE4EFFF, 0.7941: 0xF9FBFF, 0.9118: 0xF9FBFF,
                0.9706: 0xD8E9FF],
            ..Face::BLANK
        },
        pressed: Face {
            across: stops![0.0294: 0xB4C8E0, 0.0882: 0xC6DAF2, 0.3824: 0xD3E7FF, 0.5588: 0xE7F1FF,
                0.7941: 0xF2F7FF, 0.9118: 0xF2F7FF, 0.9706: 0xB4C8E0],
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xF9, 0xFB, 0xFF),
            across: stops![0.0294: 0xE1EEFF, 0.0882: 0xF9FBFF, 0.9118: 0xF9FBFF, 0.9706: 0xE1EEFF],
            ..Face::BLANK
        },
    },
    scroll_track_h: ScrollTrackFaces {
        normal: Face {
            rim: Color::rgb(0xF9, 0xFB, 0xFF),
            inner: Color::rgb(0xF9, 0xFB, 0xFF),
            halo: None,
            down: stops![0.0294: 0xD8E9FF, 0.0882: 0xE4EFFF, 0.7941: 0xF9FBFF, 0.9118: 0xF9FBFF,
                0.9706: 0xD8E9FF],
            across: stops![ramps::SCROLL_TRACK_H_NORMAL_ACROSS; 0xF6F9FF],
            mark: None,
        },
        pressed: Face {
            rim: Color::rgb(0xF2, 0xF7, 0xFF),
            inner: Color::rgb(0xF2, 0xF7, 0xFF),
            halo: None,
            down: stops![0.0294: 0xB4C8E0, 0.0882: 0xC6DAF2, 0.3824: 0xD3E7FF, 0.5588: 0xE7F1FF,
                0.7941: 0xF2F7FF, 0.9118: 0xF2F7FF, 0.9706: 0xB4C8E0],
            across: stops![ramps::SCROLL_TRACK_H_PRESSED_ACROSS; 0xEAF3FF],
            mark: None,
        },
        disabled: Face {
            rim: Color::rgb(0xF9, 0xFB, 0xFF),
            inner: Color::rgb(0xF9, 0xFB, 0xFF),
            halo: None,
            down: stops![0.0294: 0xD8E9FF, 0.0882: 0xE4EFFF, 0.7941: 0xF9FBFF, 0.9118: 0xF9FBFF,
                0.9706: 0xD8E9FF],
            across: stops![ramps::SCROLL_TRACK_H_DISABLED_ACROSS; 0xF6F9FF],
            mark: None,
        },
    },
    edit_border: GreyedFaces {
        normal: Face { rim: Color::rgb(0xA7, 0xA6, 0xAA), ..Face::BLANK },
        disabled: Face {
            rim: Color::rgb(0xC9, 0xC7, 0xBA),
            inner: Color::rgb(0xF5, 0xF4, 0xEA),
            ..Face::BLANK
        },
    },
    list_border: None,
    combo_drop: LitGreyedFaces {
        normal: Face {
            down: stops![0.0263: 0xA4B8D0, 0.0789: 0xFFFFFF, 0.1316: 0xFFFFFF, 0.2368: 0xEEF5FF,
                0.2895: 0xEEF5FF, 0.3947: 0xD3E7FF, 0.6053: 0xBDD1E9, 0.8684: 0xBCD0E8,
                0.9211: 0xCADEF6, 0.9737: 0x8EA2BA],
            across: stops![0.0294: 0x8599B1, 0.0882: 0xFFFFFF, 0.1471: 0xBCD0E8, 0.8529: 0xBCD0E8,
                0.9118: 0xFFFFFF, 0.9706: 0x8599B1],
            mark: Some(Color::rgb(0x5B, 0x64, 0x73)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0263: 0x52667E, 0.0789: 0xFFFFFF, 0.3421: 0xFFFFFF, 0.3947: 0xF9FBFF,
                0.4474: 0xE7F1FF, 0.5: 0xE7F1FF, 0.5526: 0xD3E7FF, 0.6579: 0xC3D7EF,
                0.8684: 0xC1D5ED, 0.9211: 0xCADEF6, 0.9737: 0x52667E],
            across: stops![0.0294: 0x52667E, 0.0882: 0xFFFFFF, 0.1471: 0xC1D5ED, 0.8529: 0xC1D5ED,
                0.9118: 0xFFFFFF, 0.9706: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0263: 0x364A62, 0.0789: 0xF2F7FF, 0.1316: 0xB3C7DF, 0.2368: 0xCEE2FA,
                0.2895: 0xCEE2FA, 0.3947: 0xFCFDFF, 0.4474: 0xFFFFFF, 0.8684: 0xFFFFFF,
                0.9211: 0xA0B4CC, 0.9737: 0x364A62],
            across: stops![0.0294: 0x364A62, 0.0882: 0xFFFFFF, 0.9118: 0xFFFFFF, 0.9706: 0x364A62],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xFF, 0xFF, 0xFF),
            inner: Color::rgb(0xD5, 0xE7, 0xFF),
            down: stops![0.0263: 0xFFFFFF, 0.0789: 0xE2EFFF, 0.1316: 0xEFF6FF, 0.8158: 0xE1EEFF,
                0.9211: 0xD5E7FF, 0.9737: 0xFFFFFF],
            across: stops![0.0294: 0xFFFFFF, 0.0882: 0xD3E7FF, 0.1471: 0xE1EEFF, 0.2059: 0xE2EFFF,
                0.5: 0xE1EEFF, 0.9118: 0xD3E7FF, 0.9706: 0xFFFFFF],
            mark: Some(Color::rgb(0xC9, 0xC9, 0xC2)),
            ..Face::BLANK
        },
    },
    tab_item: TabItemFaces {
        normal: Face {
            rim: Color::rgb(0x91, 0xA5, 0xBD),
            down: stops![0.0833: 0xFFFFFF, 0.3056: 0xFFFFFF, 0.5278: 0xE1EEFF, 0.5833: 0xE1EEFF,
                0.6389: 0xD8E9FF, 0.6944: 0xD0E4FC, 0.75: 0xCDE1F9, 0.9722: 0xB0C4DC],
            across: stops![0.0: 0xFFFFFF],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x8D, 0xA1, 0xB9),
            down: stops![0.0833: 0xFFC83C, 0.1666: 0xFFC73C, 0.1667: 0xFFFFFF, 0.3056: 0xFFFFFF,
                0.4722: 0xF2F7FF, 0.5278: 0xEAF3FF, 0.6389: 0xE7F1FF, 0.6944: 0xDFEDFF,
                0.8056: 0xD7E8FF, 0.8611: 0xCFE3FB, 0.9722: 0xC6DAF2],
            across: stops![0.0: 0xFFFFFF],
            mark: Some(Color::rgb(0xE6, 0x8B, 0x2C)),
            ..Face::BLANK
        },
        checked: Face {
            rim: Color::rgb(0x87, 0x9B, 0xB3),
            down: stops![ramps::TAB_ITEM_CHECKED_DOWN; 0xFFC83C, 0xFFC73C, 0xFBFCFF, 0xFBFCFF],
            across: stops![ramps::TAB_ITEM_CHECKED_ACROSS; 0xFFFFFF],
            mark: Some(Color::rgb(0xE6, 0x8B, 0x2C)),
            ..Face::BLANK
        },
    },
    tab_pane: RestFaces {
        normal: Face {
            rim: Color::rgb(0x87, 0x9B, 0xB3),
            inner: Color::rgb(0xFB, 0xFC, 0xFF),
            down: stops![0.0: 0xFBFCFF, 1.0: 0xF3F5FB],
            across: stops![ramps::TAB_PANE_NORMAL_ACROSS; 0xC6C5C9, 0xE4E2E7],
            ..Face::BLANK
        },
    },
    progress_bar: Face {
        down: stops![ramps::PROGRESS_BAR_NORMAL_DOWN; 0x686868, 0xBEBEBE, 0xEFEFEF, 0xFFFFFF,
            0xFFFFFF, 0xEFEFEF, 0x686868],
        ..Face::BLANK
    },
    progress_chunk: Face {
        down: stops![0.0714: 0x496A9F, 0.2143: 0x88A9DF, 0.3571: 0x739FE9, 0.5: 0x7DADFD,
            0.6429: 0x8EB9FE, 0.7857: 0x92BAFA, 0.9286: 0x496A9F],
        ..Face::BLANK
    },
    trackbar_track: Face {
        down: stops![ramps::TRACKBAR_TRACK_NORMAL_DOWN; 0x9D9C99, 0xF2F1E9, 0xF0EDE0, 0xFFFFFF],
        ..Face::BLANK
    },
    trackbar_thumb: LitGreyedFaces {
        normal: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0238: 0xB5C4CD, 0.0714: 0x7AACFD, 0.1667: 0x5390F6],
            across: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.3182: 0xF1F1F1,
                0.4091: 0xD4D4E0, 0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2,
                0.8636: 0xB7B6C4, 0.9545: 0x778892],
            mark: Some(Color::rgb(0x40, 0x71, 0xC2)),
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
            down: stops![0.0238: 0xB5C4CD, 0.0714: 0x7099DE, 0.1667: 0x4275C8],
            across: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.3182: 0xF1F1F1,
                0.4091: 0xD4D4E0, 0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2,
                0.8636: 0xB7B6C4, 0.9545: 0x778892],
            mark: Some(Color::rgb(0x33, 0x5B, 0x9E)),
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
            across: stops![ramps::TRACKBAR_THUMB_V_NORMAL_ACROSS; 0xB5C4CD, 0x80B0FE, 0x6EA4FF,
                0xD4D3E0, 0xD4D3E0, 0x4E88E9, 0x4578CE, 0x778892],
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
            across: stops![ramps::TRACKBAR_THUMB_V_PRESSED_ACROSS; 0xB5C4CD, 0x7099DE, 0x5988D6,
                0xD4D3E0, 0xD4D3E0, 0x3C69B6, 0x365FA4, 0x778892],
            ..Face::BLANK
        },
    },
    spin_up: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0xA4B8D0, 0.1875: 0xFFFFFF, 0.3125: 0xFFFFFF, 0.4375: 0xD3E7FF,
                0.5625: 0xBCD0E8, 0.6875: 0xBCD0E8, 0.8125: 0xCADEF6, 0.9375: 0x8EA2BA],
            across: stops![0.0333: 0x8599B1, 0.1: 0xC6DAF2, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xC6DAF2, 0.9667: 0x8599B1],
            mark: Some(Color::rgb(0x5B, 0x64, 0x73)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0x52667E, 0.1875: 0xFFFFFF, 0.3125: 0xFFFFFF, 0.4375: 0xE7F1FF,
                0.5625: 0xC1D5ED, 0.8125: 0xCADEF6, 0.9375: 0x52667E],
            across: stops![0.0333: 0x52667E, 0.1: 0xC6DAF2, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xC6DAF2, 0.9667: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x52667E, 0.1875: 0xF2F7FF, 0.3125: 0xB3C7DF, 0.4375: 0xFCFDFF,
                0.5625: 0xFFFFFF, 0.6875: 0xFFFFFF, 0.8125: 0xA0B4CC, 0.9375: 0x52667E],
            across: stops![0.0333: 0x52667E, 0.1: 0xC8DCF4, 0.1667: 0xF2F7FF, 0.8333: 0xF2F7FF,
                0.9: 0xC8DCF4, 0.9667: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xD7, 0xE8, 0xFF),
            inner: Color::rgb(0xDD, 0xEC, 0xFF),
            down: stops![0.0625: 0xDFEDFF, 0.1875: 0xEAF3FF, 0.9375: 0xE5F0FF],
            across: stops![0.0333: 0xE7F1FF, 0.1: 0xF2F7FF, 0.2333: 0xEAF3FF, 0.8333: 0xE2EFFF,
                0.9667: 0xD5E7FF],
            ..Face::BLANK
        },
    },
    spin_down: LitGreyedFaces {
        normal: Face {
            down: stops![0.0625: 0xA4B8D0, 0.1875: 0xFFFFFF, 0.3125: 0xFFFFFF, 0.5625: 0xEEF5FF,
                0.6875: 0xBCD0E8, 0.8125: 0xCADEF6, 0.9375: 0x8EA2BA],
            across: stops![0.0333: 0x8599B1, 0.1: 0xC6DAF2, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xC6DAF2, 0.9667: 0x8599B1],
            mark: Some(Color::rgb(0x5B, 0x64, 0x73)),
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.0625: 0x52667E, 0.1875: 0xFFFFFF, 0.5625: 0xFFFFFF, 0.6875: 0xC1D5ED,
                0.8125: 0xCADEF6, 0.9375: 0x52667E],
            across: stops![0.0333: 0x52667E, 0.1: 0xC6DAF2, 0.1667: 0xFFFFFF, 0.8333: 0xFFFFFF,
                0.9: 0xC6DAF2, 0.9667: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        pressed: Face {
            down: stops![0.0625: 0x52667E, 0.1875: 0xF2F7FF, 0.3125: 0xB3C7DF, 0.5625: 0xCEE2FA,
                0.6875: 0xFFFFFF, 0.8125: 0xA0B4CC, 0.9375: 0x52667E],
            across: stops![0.0333: 0x52667E, 0.1: 0xC8DCF4, 0.1667: 0xF2F7FF, 0.8333: 0xF2F7FF,
                0.9: 0xC8DCF4, 0.9667: 0x52667E],
            mark: Some(Color::rgb(0x6B, 0x7B, 0x84)),
            ..Face::BLANK
        },
        disabled: Face {
            rim: Color::rgb(0xD5, 0xE7, 0xFF),
            inner: Color::rgb(0xDD, 0xEC, 0xFF),
            down: stops![0.0625: 0xE7F1FF, 0.8125: 0xDFEDFF, 0.9375: 0xD5E7FF],
            across: stops![0.0333: 0xD7E8FF, 0.1: 0xE5F0FF, 0.5: 0xDDECFF, 0.6333: 0xDDECFF,
                0.7: 0xE5F0FF, 0.9667: 0xD5E7FF],
            ..Face::BLANK
        },
    },
    help_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x06, 0x49, 0xA3),
            down: stops![0.0238: 0x0649A3, 0.0714: 0x82A5DC, 0.119: 0x6491D7, 0.4048: 0x3B75D0,
                0.4524: 0x175EC5, 0.5476: 0x084EAE, 0.6429: 0x014CAF, 0.8333: 0x3162AE,
                0.9286: 0x97B1DA, 0.9762: 0x012E6E],
            across: stops![0.0238: 0x023B8B, 0.0714: 0x5D86C6, 0.119: 0x2863BC, 0.2619: 0x2764C0,
                0.3571: 0x215CB6, 0.4048: 0x215CB6, 0.4524: 0x4076CB, 0.5: 0x4279CF,
                0.5476: 0x4274C3, 0.6429: 0x285EB2, 0.7381: 0x2764C0, 0.881: 0x2A63BC,
                0.9286: 0x5D86C6, 0.9762: 0x033C8C],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x00, 0x2C, 0x6F),
            down: stops![0.0238: 0x002C6F, 0.0714: 0x7498D1, 0.119: 0x4A71AE, 0.1667: 0x5685CF,
                0.2619: 0x2760B7, 0.4048: 0x034FB4, 0.4524: 0x013F94, 0.6905: 0x0A4EAD,
                0.7381: 0x004CAF, 0.7857: 0x0050B9, 0.8333: 0x03459F, 0.881: 0x0045A1,
                0.9286: 0x6E90C5, 0.9762: 0x002056],
            across: stops![0.0238: 0x002965, 0.0714: 0x134DA2, 0.119: 0x043D8C, 0.1667: 0x0046A3,
                0.2619: 0x004EB5, 0.4048: 0x084DAC, 0.5: 0x1360CD, 0.5476: 0x0B52B4,
                0.7381: 0x004FB6, 0.881: 0x064193, 0.9286: 0x1952A7, 0.9762: 0x00286A],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x00, 0x12, 0x3E),
            down: stops![0.0238: 0x000030, 0.0714: 0x012861, 0.119: 0x1F498A, 0.2619: 0x023174,
                0.4048: 0x00225C, 0.4524: 0x001440, 0.8333: 0x001241, 0.881: 0x001748,
                0.9286: 0x144C9F, 0.9762: 0x002056],
            across: stops![0.0238: 0x00123E, 0.0714: 0x002662, 0.119: 0x001E54, 0.1667: 0x001748,
                0.3571: 0x001544, 0.4048: 0x001546, 0.4524: 0x002866, 0.5: 0x002763,
                0.5476: 0x001F55, 0.6429: 0x001546, 0.6905: 0x001A4F, 0.8333: 0x001748,
                0.9286: 0x002662, 0.9762: 0x000A35],
            mark: Some(Color::rgb(0x4E, 0x7A, 0xBE)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x3B, 0x6D, 0xAA),
            down: stops![0.0238: 0x294F7F, 0.0714: 0xAFC3DD, 0.1667: 0x5C82B3, 0.3571: 0x4071AF,
                0.4524: 0x3E72B4, 0.5476: 0x4E82C3, 0.5952: 0x6794CE, 0.881: 0x87AAD7,
                0.9286: 0x9FBADD, 0.9762: 0x3B6DAA],
            across: stops![0.0238: 0x3A6397, 0.0714: 0x80A0C9, 0.119: 0x5585C1, 0.2619: 0x5785BF,
                0.3095: 0x6E96C8, 0.3571: 0x7098CB, 0.4048: 0x6A94CA, 0.4524: 0x5682BA,
                0.5: 0x5A83B6, 0.5476: 0x739CD1, 0.6429: 0x789FD1, 0.6905: 0x759DD0,
                0.7381: 0x5785BF, 0.881: 0x5685C1, 0.9286: 0x80A0C9, 0.9762: 0x3D6598],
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
            rim: Color::rgb(0xCD, 0xCC, 0xD0),
            down: stops![0.0132: 0xCDCCD0, 0.0395: 0xFEFEFF, 0.2237: 0xF5F4F8, 0.8816: 0xF0EFF3,
                0.9868: 0xCDCCD0],
            across: stops![0.0556: 0xCDCCD0, 0.1667: 0xF4F3F7, 0.7222: 0xEDECF0, 0.8333: 0xE5E4E8,
                0.9444: 0xCDCCD0],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x9C, 0x9B, 0x9F),
            down: stops![ramps::TOOLBAR_BUTTON_PRESSED_DOWN; 0x9C9B9F, 0xDAD9DD, 0xE5E4E8, 0xDEDDE1,
                0xEAE9ED, 0x9C9B9F],
            across: stops![0.0556: 0x9C9B9F, 0.1667: 0xDCDBDF, 0.8333: 0xE3E2E6, 0.9444: 0x9C9B9F],
            ..Face::BLANK
        },
        checked: Face {
            rim: Color::rgb(0x92, 0x91, 0x95),
            down: stops![ramps::TOOLBAR_BUTTON_CHECKED_DOWN; 0x929195, 0xFFFFFF, 0xFFFFFF,
                0x929195],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_ACROSS; 0x929195, 0xFFFFFF, 0xFFFFFF,
                0x929195],
            ..Face::BLANK
        },
        checked_hot: Face {
            rim: Color::rgb(0x92, 0x91, 0x95),
            down: stops![0.0132: 0x929195, 0.0395: 0xFFFFFF, 0.8816: 0xFEFEFF, 0.9079: 0xFAF9FD,
                0.9605: 0xDFDEE2, 0.9868: 0x929195],
            across: stops![ramps::TOOLBAR_BUTTON_CHECKED_HOT_ACROSS; 0x929195, 0xFEFEFF, 0xFDFDFF,
                0xF0EFF3, 0x929195],
            ..Face::BLANK
        },
    },
    toolbar_separator: RestFaces {
        normal: Face { rim: Color::rgb(0xD6, 0xD5, 0xD9), ..Face::BLANK },
    },
    rebar: RestFaces {
        normal: Face {
            rim: Color::rgb(0xD6, 0xD5, 0xD9),
            inner: Color::rgb(0xE4, 0xE2, 0xE7),
            down: stops![0.0385: 0xEEEDF0, 0.8846: 0xEEEDF0, 0.9615: 0xD6D5D9],
            across: stops![0.0016: 0xF8F8F9, 0.9984: 0xE4E2E7],
            ..Face::BLANK
        },
    },
    rebar_band: RestFaces {
        normal: Face {
            down: stops![ramps::REBAR_BAND_NORMAL_DOWN; 0xD6D5D9, 0xFFFFFF],
            ..Face::BLANK
        },
    },
    header_item: LitFaces {
        normal: Face {
            down: stops![0.025: 0xFFFFFF, 0.925: 0xFFFFFF, 0.975: 0xDEDEDF],
            across: stops![0.0278: 0xFFFFFF, 0.9167: 0xFFFFFF, 0.9722: 0xD6D5D9],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.025: 0xFFFFFF, 0.775: 0xFFFFFF, 0.825: 0xF9B119, 0.875: 0xFAC746,
                0.925: 0xF9B119, 0.975: 0xDEDEDF],
            across: stops![0.0278: 0xFFFFFF, 0.9167: 0xFFFFFF, 0.9722: 0xD6D5D9],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0xB4, 0xB7, 0xBC),
            down: stops![0.025: 0xC3C6CB, 0.125: 0xFFFFFF, 0.925: 0xFFFFFF, 0.975: 0xB4B7BC],
            ..Face::BLANK
        },
    },
    header_filler: RestFaces {
        normal: Face {
            down: stops![0.025: 0xFFFFFF, 0.925: 0xFFFFFF, 0.975: 0xDEDEDF],
            ..Face::BLANK
        },
    },
    status_bar: RestFaces {
        normal: Face {
            down: stops![0.0217: 0xDCDFE4, 0.1087: 0xF0F3F8, 0.9783: 0xF0F3F8],
            across: stops![0.0074: 0xF0F3F8],
            ..Face::BLANK
        },
    },
    status_pane: RestFaces { normal: Face { across: stops![0.5: 0xD6D5D9], ..Face::BLANK } },
    task_pane: RestFaces {
        normal: Face {
            inner: Color::rgb(0x20, 0x5E, 0xBB),
            down: stops![ramps::TASK_PANE_NORMAL_DOWN; 0x3877D8, 0x0448A3],
            ..Face::BLANK
        },
    },
    task_group_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0x00, 0x29, 0x6A),
            down: stops![0.0217: 0x00296A, 0.0652: 0x81A9E7, 0.1087: 0x6C9BE4, 0.1957: 0x5C8FDF,
                0.2826: 0x4780D9, 0.413: 0x3A78D9, 0.4565: 0x2F6ED0, 0.5: 0x3871CA,
                0.5435: 0x0451B6, 0.9783: 0x023780],
            across: stops![0.0027: 0x00296A, 0.0081: 0x0551B6, 0.9919: 0x0551B6, 0.9973: 0x00296A],
            ..Face::BLANK
        },
    },
    task_group_body: RestFaces {
        normal: Face {
            rim: Color::rgb(0x00, 0x29, 0x6A),
            across: stops![ramps::TASK_GROUP_BODY_NORMAL_ACROSS; 0x00296A, 0xFFFFFF, 0x00296A],
            ..Face::BLANK
        },
    },
    task_collapse: Face {
        rim: Color::rgb(0x00, 0x29, 0x6A),
        inner: Color::rgb(0x03, 0x39, 0x84),
        mark: Some(Color::rgb(0x9D, 0xBA, 0xE6)),
        ..Face::BLANK
    },
    task_collapse_hot: Face {
        rim: Color::rgb(0x00, 0x29, 0x6A),
        inner: Color::rgb(0x03, 0x39, 0x84),
        mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
        ..Face::BLANK
    },
    explorer_bar_header: RestFaces {
        normal: Face {
            rim: Color::rgb(0xA7, 0xA6, 0xAA),
            across: stops![ramps::EXPLORER_BAR_HEADER_NORMAL_ACROSS; 0xF8F8F9, 0xE4E2E7],
            ..Face::BLANK
        },
    },
    explorer_bar_close_hot: Face {
        rim: Color::rgb(0xCD, 0xCC, 0xD0),
        down: stops![0.0294: 0xCDCCD0, 0.0882: 0xFEFEFF, 0.7353: 0xF0EFF3, 0.9706: 0xCDCCD0],
        across: stops![0.025: 0xCDCCD0, 0.075: 0xF3F2F6, 0.825: 0xF1F0F4, 0.925: 0xE4E3E7,
            0.975: 0xCDCCD0],
        mark: Some(Color::rgb(0x00, 0x00, 0x00)),
        ..Face::BLANK
    },
    explorer_bar_close_pressed: Face {
        rim: Color::rgb(0x9C, 0x9B, 0x9F),
        down: stops![0.0294: 0x9C9B9F, 0.0882: 0xDAD9DD, 0.1471: 0xE1E0E4, 0.7353: 0xDEDDE1,
            0.9118: 0xEAE9ED, 0.9706: 0x9C9B9F],
        across: stops![0.025: 0x9C9B9F, 0.075: 0xDCDBDF, 0.925: 0xE3E2E6, 0.975: 0x9C9B9F],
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
        radius: 9.5,
        rim_width: 2.0,
        rim: [Color::rgb(0xA3, 0xB9, 0xD7), Color::rgb(0xC1, 0xCB, 0xD8)],
        rim_axis: (0.53, -0.85),
        shading: Shading::Banded {
            ring: Some(6.5),
            gloss: (4.6, 1.6, -5.6),
            glow: (5.0, 2.5, 5.2),
        },
        chevron: FINE,
        states: [
            banded(
                [Color::rgb(0xF2, 0xF6, 0xFA), Color::rgb(0xBD, 0xC6, 0xD2)],
                Color::rgb(0xFF, 0xFF, 0xFF),
                Color::rgb(0xC7, 0xCE, 0xD7),
                Color::rgb(0xA5, 0xB7, 0xCF),
                Color::rgb(0x6D, 0x97, 0xCF),
                Color::rgb(0x67, 0x7F, 0xA0),
            ),
            banded(
                [Color::rgb(0xE4, 0xEA, 0xF4), Color::rgb(0xA6, 0xB7, 0xCF)],
                Color::rgb(0xFF, 0xFF, 0xFF),
                Color::rgb(0xB8, 0xC6, 0xD8),
                Color::rgb(0x26, 0x6A, 0xBF),
                Color::rgb(0x2D, 0x6E, 0xC1),
                Color::rgb(0x55, 0x78, 0xA7),
            ),
            banded(
                [Color::rgb(0xD0, 0xD6, 0xDE), Color::rgb(0x9A, 0xAA, 0xC0)],
                Color::rgb(0xEA, 0xEA, 0xE6),
                Color::rgb(0xAB, 0xB8, 0xC9),
                Color::rgb(0x30, 0x6B, 0xB7),
                Color::rgb(0x32, 0x6C, 0xB6),
                Color::rgb(0x54, 0x74, 0xA0),
            ),
        ],
    },
    start_menu: StartMenu {
        band: stops![0.0: 0xB1C8E6, 0.08: 0x9AB6DD, 0.5: 0x6E99D4, 0.92: 0x5684C3, 1.0: 0x416DAA],
        edge: Color::rgb(0x50, 0x7D, 0xBA),
        accent: Color::rgb(0xF2, 0xA8, 0x52),
        band_ink: Color::rgb(0xFF, 0xFF, 0xFF),
        band_shadow: Color::rgb(0x20, 0x3F, 0x75),
        places: Color::rgb(0xE3, 0xED, 0xF9),
        places_edge: Color::rgb(0xA9, 0xC2, 0xE4),
        places_ink: Color::rgb(0x00, 0x33, 0x7C),
        rule: Color::rgb(0xD6, 0xDB, 0xE3),
    },
    welcome_band: Color::rgb(0x08, 0x25, 0x5A),
    welcome_field: Color::rgb(0x3A, 0x66, 0xA4),
    welcome_glow: Color::rgb(0x38, 0x75, 0xC8),
    welcome_rule: Color::rgb(0xD0, 0xE0, 0xF4),
    welcome_text: Color::rgb(0xFF, 0xFF, 0xFF),
    welcome_tile_hot: Color::rgb(0x3E, 0x75, 0xC4),
    welcome_tile_frame: Color::rgb(0xFF, 0xFF, 0xFF),
};
