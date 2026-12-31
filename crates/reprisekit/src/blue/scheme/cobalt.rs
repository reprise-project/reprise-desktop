use super::*;
use crate::theme::Color;

pub const COBALT: Scheme = Scheme {
    system: ColorScheme {
        active_title: Color::rgb(0x00, 0x33, 0x7C),
        gradient_active_title: Color::rgb(0x54, 0x8A, 0xDF),
        inactive_title: Color::rgb(0x71, 0x97, 0xC7),
        gradient_inactive_title: Color::rgb(0x8B, 0xAC, 0xD6),
        background: Color::rgb(0x00, 0x00, 0x40),
        hilight: Color::rgb(0x00, 0x33, 0x7C),
        menu_hilight: Color::rgb(0x00, 0x33, 0x7C),
        hot_light: Color::rgb(0x00, 0x00, 0x37),
        menu_band: Color::rgb(0x00, 0x28, 0x5F),
        gradient_menu_band: Color::rgb(0x2E, 0x64, 0xC0),
        menu_band_top: Color::rgb(0x00, 0x0F, 0x26),
        ..OBSIDIAN.system
    },
    inks: Inks {
        title_inactive: Color::rgb(0x00, 0x20, 0x57),
        title_shadow: Color::rgb(0x00, 0x08, 0x35),
        start_shadow: Color::rgb(0x28, 0x3C, 0x62),
        bar_text: Color::rgb(0x00, 0x00, 0x00),
        task_normal: Color::rgb(0x00, 0x0B, 0x35),
        group_label: Color::rgb(0x00, 0x33, 0x7C),
        calendar_letters: Color::rgb(0x00, 0x20, 0x5A),
        task_title: Color::rgb(0xD9, 0xE1, 0xF6),
        task_link: Color::rgb(0x00, 0x0B, 0x35),
        task_link_hot: Color::rgb(0x00, 0x3F, 0x96),
        ..OBSIDIAN.inks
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
    taskbar: Face {
        down: stops![0.0167: 0x5080C1, 0.05: 0xA1BADC, 0.0833: 0x9AB6DD, 0.15: 0x99B6DD,
            0.45: 0x79A2D9, 0.5167: 0x79A2D9, 0.55: 0x6896D3, 0.75: 0x5A89C8, 0.95: 0x5484C3,
            0.9833: 0x507AB2],
        ..Face::BLANK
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
    tray_area: Face {
        down: stops![0.0167: 0x73859E, 0.05: 0xFBFDFF, 0.4167: 0xB9C6D6, 0.5167: 0xB5C3D6,
            0.55: 0xA9BCD5, 0.5833: 0xA3B7D3, 0.8167: 0x8AA6CD, 0.95: 0x759ACC, 0.9833: 0x8AA3C4],
        across: stops![0.125: 0xB5C3D6, 0.375: 0xAFBFD5, 0.875: 0xAFBFD5],
        ..Face::BLANK
    },
    check_box: CheckBoxFaces {
        normal_checked: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_NORMAL_CHECKED_DOWN; 0x1C5180, 0xE0E0DB, 0xF9F9F8,
                0x1C5180],
            mark: Some(Color::rgb(0x4A, 0x7E, 0xD6)),
            ..Face::BLANK
        },
        pressed_checked: Face {
            rim: Color::rgb(0x1C, 0x51, 0x80),
            down: stops![ramps::CHECK_BOX_PRESSED_CHECKED_DOWN; 0x1C5180, 0xB7B7AD, 0xE6E5D6,
                0x1C5180],
            mark: Some(Color::rgb(0x3C, 0x69, 0xB3)),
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
        ..OBSIDIAN.check_box
    },
    radio: RadioFaces {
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
        ..OBSIDIAN.radio
    },
    progress_chunk: Face {
        down: stops![0.0714: 0x496A9F, 0.2143: 0x88A9DF, 0.3571: 0x739FE9, 0.5: 0x7DADFD,
            0.6429: 0x8EB9FE, 0.7857: 0x92BAFA, 0.9286: 0x496A9F],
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
        pressed: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0238: 0xB5C4CD, 0.0714: 0x7099DE, 0.1667: 0x4275C8],
            across: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.3182: 0xF1F1F1,
                0.4091: 0xD4D4E0, 0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2,
                0.8636: 0xB7B6C4, 0.9545: 0x778892],
            mark: Some(Color::rgb(0x33, 0x5B, 0x9E)),
            ..Face::BLANK
        },
        ..OBSIDIAN.trackbar_thumb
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
        pressed: Face {
            rim: Color::rgb(0xB5, 0xC4, 0xCD),
            down: stops![0.0455: 0xB5C4CD, 0.1364: 0xD4D3E1, 0.2273: 0xFFFFFF, 0.5: 0xD4D3E1,
                0.5909: 0xD4D4E0, 0.6818: 0xC6C6D2, 0.7727: 0xC6C6D2, 0.8636: 0xB7B6C4,
                0.9545: 0x778892],
            across: stops![ramps::TRACKBAR_THUMB_V_PRESSED_ACROSS; 0xB5C4CD, 0x7099DE, 0x5988D6,
                0xD4D3E0, 0xD4D3E0, 0x3C69B6, 0x365FA4, 0x778892],
            ..Face::BLANK
        },
        ..OBSIDIAN.trackbar_thumb_v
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
    task_pane: Face {
        inner: Color::rgb(0x20, 0x5E, 0xBB),
        down: stops![ramps::TASK_PANE_NORMAL_DOWN; 0x3877D8, 0x0448A3],
        ..Face::BLANK
    },
    task_group_header: Face {
        rim: Color::rgb(0x00, 0x29, 0x6A),
        down: stops![0.0217: 0x00296A, 0.0652: 0x81A9E7, 0.1087: 0x6C9BE4, 0.1957: 0x5C8FDF,
            0.2826: 0x4780D9, 0.413: 0x3A78D9, 0.4565: 0x2F6ED0, 0.5: 0x3871CA, 0.5435: 0x0451B6,
            0.9783: 0x023780],
        across: stops![0.0027: 0x00296A, 0.0081: 0x0551B6, 0.9919: 0x0551B6, 0.9973: 0x00296A],
        ..Face::BLANK
    },
    task_group_body: Face {
        rim: Color::rgb(0x00, 0x29, 0x6A),
        across: stops![ramps::TASK_GROUP_BODY_NORMAL_ACROSS; 0x00296A, 0xFFFFFF, 0x00296A],
        ..Face::BLANK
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
            banded([0xF2F6FA, 0xBDC6D2], 0xFFFFFF, 0xC7CED7, 0xA5B7CF, 0x6D97CF, 0x677FA0),
            banded([0xE4EAF4, 0xA6B7CF], 0xFFFFFF, 0xB8C6D8, 0x266ABF, 0x2D6EC1, 0x5578A7),
            banded([0xD0D6DE, 0x9AAAC0], 0xEAEAE6, 0xABB8C9, 0x306BB7, 0x326CB6, 0x5474A0),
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
    welcome_tile_hot: Color::rgb(0x3E, 0x75, 0xC4),
    welcome_tile_frame: Color::rgb(0xFF, 0xFF, 0xFF),
    ..OBSIDIAN
};
