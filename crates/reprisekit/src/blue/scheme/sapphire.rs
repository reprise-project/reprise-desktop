use super::*;
use crate::theme::Color;

pub const SAPPHIRE: Scheme = Scheme {
    system: ColorScheme {
        active_title: Color::rgb(0x33, 0x5E, 0xA8),
        background: Color::rgb(0x00, 0x00, 0x40),
        hilight: Color::rgb(0x33, 0x5E, 0xA8),
        menu_hilight: Color::rgb(0x33, 0x5E, 0xA8),
        menu_band: Color::rgb(0x1C, 0x3A, 0x78),
        gradient_menu_band: Color::rgb(0x33, 0x5E, 0xA8),
        menu_band_top: Color::rgb(0x0A, 0x18, 0x38),
        ..OBSIDIAN.system
    },
    inks: Inks {
        title_inactive: Color::rgb(0x0C, 0x2A, 0x66),
        bar_text: Color::rgb(0x00, 0x00, 0x00),
        group_label: Color::rgb(0x33, 0x5E, 0xA8),
        task_title: Color::rgb(0xD9, 0xE1, 0xF6),
        task_link: Color::rgb(0x00, 0x22, 0x80),
        ..OBSIDIAN.inks
    },
    caption: FrameFaces {
        normal: Face {
            rim: Color::rgb(0x2A, 0x4D, 0xAB),
            inner: Color::rgb(0x2C, 0x55, 0xB1),
            down: stops![0.0167: 0x2A4DAB, 0.05: 0x99C6F1, 0.0833: 0x83C2ED, 0.3833: 0x64A3EA,
                0.4833: 0x5593DE, 0.5167: 0x3980D2, 0.8833: 0x2E57B1, 0.95: 0x2C55B1,
                0.9833: 0x254394],
            across: stops![0.0075: 0x3262BD, 0.0224: 0x8BBBE8, 0.0373: 0x5581CF, 0.0522: 0x397CD0,
                0.9478: 0x397CD0, 0.9627: 0x5682CF, 0.9776: 0x8BBBE8, 0.9925: 0x3262BD],
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x4D, 0x73, 0xC3),
            inner: Color::rgb(0x90, 0xC3, 0xE6),
            down: stops![0.0167: 0x4D73C3, 0.05: 0x85B3E3, 0.0833: 0x4F74B7, 0.5167: 0x5B92CF,
                0.55: 0x6FA1D9, 0.65: 0x7AADE3, 0.9167: 0x90C3E6, 0.95: 0x90C3E6, 0.9833: 0x79A6E3],
            across: stops![0.0075: 0x5185D1, 0.0224: 0x88B2E1, 0.0373: 0x74A6DD, 0.097: 0x6599D4,
                0.903: 0x6599D4, 0.9627: 0x74A6DD, 0.9776: 0x88B2E1, 0.9925: 0x5185D1],
            ..Face::BLANK
        },
    },
    max_caption: FrameFaces {
        normal: Face {
            down: stops![0.0192: 0x2A4DAB, 0.0577: 0x99C6F1, 0.0962: 0x83C2ED, 0.3269: 0x6DAAE9,
                0.3654: 0x5A98E1, 0.4038: 0x5593DE, 0.4423: 0x3980D2, 0.8654: 0x2E57B1,
                0.9423: 0x2C55B1, 0.9808: 0x254394],
            across: stops![0.0075: 0x3778CB],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.0192: 0x4D73C3, 0.0577: 0x85B3E3, 0.0962: 0x4F74B7, 0.3269: 0x5582C2,
                0.3654: 0x598ECB, 0.4423: 0x5B92CF, 0.4808: 0x6FA1D9, 0.5962: 0x7AADE3,
                0.9038: 0x90C3E6, 0.9423: 0x90C3E6, 0.9808: 0x79A6E3],
            across: stops![0.0075: 0x74A5DD],
            ..Face::BLANK
        },
    },
    frame_left: FrameFaces {
        normal: Face {
            across: stops![ramps::FRAME_LEFT_NORMAL_ACROSS; 0x3262BD, 0x84B0DF, 0x5E89CB, 0x254394],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0x579CE2, 0.375: 0x97C4E9, 0.625: 0x82BFEC, 0.875: 0x69A1EB],
            ..Face::BLANK
        },
    },
    frame_right: FrameFaces {
        normal: Face {
            across: stops![0.125: 0x254394, 0.375: 0x5E89CB, 0.625: 0x84B0DF, 0.875: 0x3262BD],
            ..Face::BLANK
        },
        inactive: Face {
            across: stops![0.125: 0x69A1EB, 0.375: 0x82BFEC, 0.625: 0x97C4E9, 0.875: 0x579CE2],
            ..Face::BLANK
        },
    },
    frame_bottom: FrameFaces {
        normal: Face {
            down: stops![0.125: 0x254394, 0.375: 0x5E89CB, 0.625: 0x84B0DF, 0.875: 0x3262BD],
            ..Face::BLANK
        },
        inactive: Face {
            down: stops![0.125: 0x69A1EB, 0.375: 0x82BFEC, 0.625: 0x97C4E9, 0.875: 0x579CE2],
            ..Face::BLANK
        },
    },
    min_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x4D, 0x73, 0xC3),
            down: stops![0.0238: 0x4D73C3, 0.0714: 0x9EC2EA, 0.119: 0x83B4E6, 0.4048: 0x649EE2,
                0.4524: 0x4A8CD9, 0.5476: 0x3B7DCB, 0.6429: 0x3E7CC6, 0.8333: 0x628BC7,
                0.9286: 0xAECBE7, 0.9762: 0x285B94],
            across: stops![0.0238: 0x3D68AC, 0.0714: 0x83A9DA, 0.119: 0x628BD3, 0.2143: 0x628CD6,
                0.2619: 0x669FDD, 0.5476: 0x669FDD, 0.5952: 0x628CD6, 0.881: 0x628CD3,
                0.9286: 0x83A9DA, 0.9762: 0x3E69AD],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x2E, 0x55, 0xA0),
            down: stops![0.0238: 0x2E55A0, 0.0714: 0x8DBAE0, 0.119: 0x6B9AC5, 0.1667: 0x6CAEDC,
                0.2619: 0x54A9E7, 0.4048: 0x388EF0, 0.4524: 0x216BE7, 0.5952: 0x2870E8,
                0.6429: 0x2C73C6, 0.7381: 0x3478C9, 0.7857: 0x397DDC, 0.8333: 0x3773C4,
                0.881: 0x3F74BB, 0.9286: 0x90B1D9, 0.9762: 0x1C4988],
            across: stops![0.0238: 0x295294, 0.0714: 0x477BBC, 0.119: 0x316BB1, 0.1667: 0x3574C7,
                0.2619: 0x3C85E1, 0.5476: 0x3C86E2, 0.5952: 0x3879E3, 0.7381: 0x3879E3,
                0.881: 0x336FB8, 0.9286: 0x4B7FC0, 0.9762: 0x2A5395],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x17, 0x36, 0x70),
            down: stops![0.0238: 0x141D4F, 0.0714: 0x375281, 0.119: 0x5174A8, 0.2619: 0x2B5D9F,
                0.4048: 0x1D4B8F, 0.4524: 0x10367A, 0.8333: 0x0C347C, 0.881: 0x153B80,
                0.9286: 0x4E78BA, 0.9762: 0x1C4988],
            across: stops![0.0238: 0x173670, 0.0714: 0x284F91, 0.119: 0x1D4781, 0.1667: 0x153B80,
                0.2143: 0x153B80, 0.2619: 0x1C4A84, 0.5476: 0x1C4A84, 0.5952: 0x153B80,
                0.8333: 0x153B80, 0.9286: 0x284F91, 0.9762: 0x0E2C64],
            mark: Some(Color::rgb(0x78, 0xA2, 0xD8)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x4D, 0x73, 0xC3),
            down: stops![0.0238: 0x285B94, 0.0714: 0xAECBE7, 0.1667: 0x628BC7, 0.3571: 0x3E7CC6,
                0.4524: 0x3B7DCB, 0.5476: 0x4A8CD9, 0.5952: 0x649EE2, 0.881: 0x83B4E6,
                0.9286: 0x9EC2EA, 0.9762: 0x4D73C3],
            across: stops![0.0238: 0x3D6EAC, 0.0714: 0x83A9DA, 0.119: 0x628BD8, 0.2143: 0x628CD6,
                0.2619: 0x5388CD, 0.5476: 0x5388CD, 0.5952: 0x628CD6, 0.881: 0x628CD8,
                0.9286: 0x83A9DA, 0.9762: 0x3E70AD],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    close_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x4D, 0x73, 0xC3),
            down: stops![0.0238: 0x4D73C3, 0.0714: 0xE6A99C, 0.119: 0xD48F80, 0.2143: 0xDB8673,
                0.2619: 0xCC8876, 0.3095: 0xD87F71, 0.4048: 0xD97767, 0.4524: 0xC95138,
                0.5: 0xC55036, 0.5952: 0xD44F32, 0.6905: 0xDF624C, 0.7381: 0xDA755D,
                0.7857: 0xE98668, 0.881: 0xEAA492, 0.9286: 0xEDC3B7, 0.9762: 0x285B94],
            across: stops![0.0238: 0x3D68AC, 0.0714: 0xE19A93, 0.119: 0xDD7A64, 0.1667: 0xE27762,
                0.2619: 0xCE7F7A, 0.3095: 0xCF887E, 0.5: 0xD38475, 0.5952: 0xD9867A,
                0.6905: 0xD98576, 0.7381: 0xCF7F6E, 0.8333: 0xE27762, 0.881: 0xDE7A64,
                0.9286: 0xE49890, 0.9762: 0x3E69AD],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x4D, 0x73, 0xC3),
            down: stops![0.0238: 0x4D73C3, 0.0714: 0xDF918A, 0.119: 0xCE7675, 0.2143: 0xCF7364,
                0.3095: 0xCB736D, 0.3571: 0xC76451, 0.4048: 0xC75F4C, 0.4524: 0xB73925,
                0.5952: 0xC03721, 0.6429: 0xCC4029, 0.6905: 0xD35B48, 0.7857: 0xE46D58,
                0.881: 0xE38C81, 0.9286: 0xE8AAA5, 0.9762: 0x285B94],
            across: stops![0.0238: 0x3D68AC, 0.0714: 0xD7837D, 0.119: 0xC85136, 0.1667: 0xCF4F35,
                0.2143: 0xC3583F, 0.2619: 0xB76356, 0.4048: 0xCE7D71, 0.5476: 0xD68678,
                0.6905: 0xD07364, 0.7381: 0xBE6953, 0.8333: 0xD0543A, 0.881: 0xC85136,
                0.9286: 0xD9837B, 0.9762: 0x3E69AD],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x17, 0x36, 0x70),
            down: stops![0.0238: 0x141D4F, 0.0714: 0xB95050, 0.119: 0xDD7676, 0.2143: 0xCA6161,
                0.3571: 0xBE5656, 0.4048: 0xB24949, 0.4524: 0x9A3131, 0.8333: 0x993131,
                0.881: 0xA13939, 0.9286: 0xE98182, 0.9762: 0x1C4988],
            across: stops![0.0238: 0x173670, 0.0714: 0xB8505A, 0.119: 0x9D4749, 0.1667: 0x9D3949,
                0.2143: 0x9D3949, 0.2619: 0xA1494C, 0.3095: 0x9D3949, 0.3571: 0x9D394F,
                0.4048: 0xA14950, 0.4524: 0xAD4C53, 0.5476: 0xAD4C53, 0.5952: 0xA14950,
                0.6429: 0x9D394F, 0.6905: 0x9D3949, 0.7381: 0xA1494F, 0.7857: 0x9D3949,
                0.8333: 0x9D3949, 0.881: 0x9D4449, 0.9286: 0xB8505A, 0.9762: 0x0E2C64],
            mark: Some(Color::rgb(0xDD, 0x98, 0x87)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x4D, 0x73, 0xC3),
            down: stops![0.0238: 0x285B94, 0.0714: 0xAECBE7, 0.1667: 0x628BC7, 0.3571: 0x3E7CC6,
                0.4524: 0x3B7DCB, 0.5476: 0x4A8CD9, 0.5952: 0x649EE2, 0.881: 0x83B4E6,
                0.9286: 0x9EC2EA, 0.9762: 0x4D73C3],
            across: stops![0.0238: 0x3D6EAC, 0.0714: 0x83A9DA, 0.119: 0x628BD8, 0.3571: 0x628CD6,
                0.4048: 0x6FA6D6, 0.5: 0x669FDB, 0.5952: 0x6FA6D6, 0.6429: 0x628CD6,
                0.881: 0x628CD8, 0.9286: 0x83A9DA, 0.9762: 0x3E70AD],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    taskbar: Face {
        down: stops![0.0167: 0x2A4DAB, 0.05: 0x99C6F1, 0.0833: 0x83C2ED, 0.15: 0x83C1ED,
            0.45: 0x5895DF, 0.5167: 0x5895DF, 0.55: 0x397DD0, 0.75: 0x3261BB, 0.95: 0x2C55B1,
            0.9833: 0x254394],
        ..Face::BLANK
    },
    start_button: LitFaces {
        normal: Face {
            rim: Color::rgb(0x3B, 0x5B, 0x7E),
            inner: Color::rgb(0xED, 0xF6, 0xF1),
            down: stops![0.0167: 0x3B5B7E, 0.05: 0xEDF6F1, 0.1167: 0x84C48D, 0.15: 0x81C38A,
                0.2833: 0x58B559, 0.5167: 0x41A949, 0.55: 0x0F9218, 0.6167: 0x12941D,
                0.7167: 0x11A720, 0.8167: 0x11BE19, 0.9167: 0x09C90E, 0.95: 0x10CB17,
                0.9833: 0x0BC911],
            across: stops![0.0051: 0x3DAB49, 0.0859: 0x3EB34A, 0.8838: 0x3DB349, 0.9343: 0x3DAD48,
                0.9444: 0x32A94A, 0.9646: 0x329748, 0.9747: 0x34935F, 0.9848: 0x559591,
                0.9949: 0x407AA9],
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x3B, 0x5B, 0x7E),
            down: stops![0.0167: 0x3B5B7E, 0.05: 0xEDF6F1, 0.1167: 0x88C691, 0.1833: 0x83C58B,
                0.2833: 0x63BD64, 0.3167: 0x5DBB60, 0.5167: 0x5DCE68, 0.55: 0x17CF25,
                0.65: 0x23E036, 0.7167: 0x1DE737, 0.75: 0x1DE92B, 0.8167: 0x1DEB2A,
                0.9167: 0x0DE315, 0.95: 0x16E020, 0.9833: 0x0ED916],
            across: stops![0.0051: 0x3EAD4B, 0.0152: 0x3EAE4B, 0.0253: 0x52B757, 0.0556: 0x40BD4F,
                0.096: 0x43C454, 0.1061: 0x4BD261, 0.7727: 0x4BD261, 0.7929: 0x47C85B,
                0.904: 0x42C352, 0.9343: 0x46B850, 0.9444: 0x46B352, 0.9545: 0x52B05E,
                0.9646: 0x4CAE54, 0.9747: 0x58A782, 0.9848: 0x589F95, 0.9949: 0x427BB2],
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x2D, 0x40, 0x53),
            down: stops![0.0167: 0x2D4053, 0.05: 0x136617, 0.0833: 0x4F9F52, 0.15: 0x41954B,
                0.2833: 0x1E801F, 0.5167: 0x117015, 0.55: 0x025604, 0.7833: 0x005500,
                0.8833: 0x006400, 0.95: 0x017E02, 0.9833: 0x018302],
            across: stops![0.0051: 0x0E7211, 0.9343: 0x107314, 0.9646: 0x136B17, 0.9747: 0x1F673A,
                0.9848: 0x2C643C, 0.9949: 0x3A7590],
            ..Face::BLANK
        },
    },
    task_button: TaskButtonFaces {
        normal: Face {
            down: stops![0.02: 0x83C2ED, 0.06: 0x7592CA, 0.1: 0x94C5EF, 0.14: 0x80C0ED,
                0.22: 0x5C97D9, 0.3: 0x3A74C0, 0.5: 0x3570BE, 0.54: 0x326CBC, 0.58: 0x2F69BA,
                0.9: 0x2C54B0, 0.94: 0x224595, 0.98: 0x003879],
            across: stops![0.0192: 0x5895DF, 0.0577: 0x4667B3, 0.0962: 0x5896D3, 0.9038: 0x5896D3,
                0.9423: 0x4667B3, 0.9808: 0x5896DF],
            ..Face::BLANK
        },
        hot: Face {
            down: stops![0.02: 0x83C2ED, 0.06: 0x4673CC, 0.1: 0x67A4E6, 0.14: 0x509DE0,
                0.34: 0x3778DC, 0.38: 0x3270D5, 0.46: 0x3270D5, 0.5: 0x2D68CA, 0.54: 0x1B52B8,
                0.58: 0x174AB2, 0.66: 0x1643A2, 0.9: 0x112A87, 0.94: 0x102372, 0.98: 0x260859],
            across: stops![0.0192: 0x5895DF, 0.0577: 0x2B3DAC, 0.0962: 0x2D68CA, 0.9038: 0x2D68CA,
                0.9423: 0x2B3DAC, 0.9808: 0x5896DF],
            ..Face::BLANK
        },
        checked: Face {
            down: stops![0.02: 0x83C2ED, 0.06: 0x030337, 0.1: 0x375281, 0.14: 0x5174A8,
                0.3: 0x2B5D9F, 0.38: 0x215195, 0.46: 0x215195, 0.5: 0x1D4B8F, 0.54: 0x10367A,
                0.86: 0x0C337B, 0.94: 0x204384, 0.98: 0x9CA9BD],
            across: stops![0.0192: 0x5895DF, 0.0577: 0x062868, 0.0962: 0x1D4184, 0.1346: 0x204B83,
                0.8654: 0x204B83, 0.9038: 0x1D4184, 0.9423: 0x062868, 0.9808: 0x5896DF],
            ..Face::BLANK
        },
        checked_hot: Face {
            down: stops![0.02: 0x83C2ED, 0.06: 0x04044C, 0.1: 0x5178BC, 0.14: 0x7DB3D7,
                0.3: 0x4DA7EC, 0.38: 0x3E98F1, 0.46: 0x3E98F1, 0.5: 0x378EF3, 0.54: 0x1E67E9,
                0.62: 0x216BF0, 0.78: 0x1A65EA, 0.86: 0x165CDD, 0.9: 0x2A6EE0, 0.94: 0x3670D9,
                0.98: 0xD8DEE5],
            across: stops![0.0192: 0x5895DF, 0.0577: 0x072D74, 0.0962: 0x224893, 0.1731: 0x265BA5,
                0.3654: 0x326FD9, 0.5192: 0x3778E9, 0.6731: 0x326FD9, 0.8269: 0x285FB0,
                0.9038: 0x244B9B, 0.9423: 0x072F79, 0.9808: 0x5896DF],
            ..Face::BLANK
        },
    },
    tray_area: Face {
        down: stops![0.0167: 0x3E647E, 0.05: 0xFBFDFF, 0.4167: 0xCADBF3, 0.5167: 0xC4D5F1,
            0.55: 0xADC7EB, 0.5833: 0xA1BFE5, 0.8167: 0x759ED3, 0.95: 0x5086C9, 0.9833: 0x7498C5],
        across: stops![0.125: 0xC3D6F1, 0.375: 0xB8CEEE, 0.875: 0xB8CEEE],
        ..Face::BLANK
    },
    help_button: CaptionButtonFaces {
        normal: Face {
            rim: Color::rgb(0x4D, 0x73, 0xC3),
            down: stops![0.0238: 0x4D73C3, 0.0714: 0x9EC2EA, 0.119: 0x83B4E6, 0.4048: 0x649EE2,
                0.4524: 0x4A8CD9, 0.5476: 0x3B7DCB, 0.6429: 0x3E7CC6, 0.8333: 0x628BC7,
                0.9286: 0xAECBE7, 0.9762: 0x285B94],
            across: stops![0.0238: 0x3D68AC, 0.0714: 0x83A9DA, 0.119: 0x628BD3, 0.2619: 0x628CD6,
                0.3571: 0x5388CD, 0.4048: 0x5388CD, 0.4524: 0x669FDD, 0.5: 0x69A1E1,
                0.5476: 0x649ED6, 0.6429: 0x5D88CA, 0.7381: 0x628CD6, 0.881: 0x628CD3,
                0.9286: 0x83A9DA, 0.9762: 0x3E69AD],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        hot: Face {
            rim: Color::rgb(0x2E, 0x55, 0xA0),
            down: stops![0.0238: 0x2E55A0, 0.0714: 0x8DBAE0, 0.119: 0x6B9AC5, 0.1667: 0x6CAEDC,
                0.2619: 0x4E8DCC, 0.4048: 0x387DD7, 0.4524: 0x216ACB, 0.6905: 0x3077E5,
                0.7381: 0x3478D9, 0.7857: 0x397DDC, 0.8333: 0x3773C4, 0.881: 0x3F74BB,
                0.9286: 0x90B1D9, 0.9762: 0x1C4988],
            across: stops![0.0238: 0x295294, 0.0714: 0x477BBC, 0.119: 0x316BB1, 0.1667: 0x3574C7,
                0.2619: 0x3878E2, 0.4048: 0x3676DF, 0.5: 0x3F90DE, 0.5476: 0x3A7DDD,
                0.7381: 0x3879E3, 0.881: 0x336FB8, 0.9286: 0x4B7FC0, 0.9762: 0x2A5395],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
        pressed: Face {
            rim: Color::rgb(0x17, 0x36, 0x70),
            down: stops![0.0238: 0x141D4F, 0.0714: 0x375281, 0.119: 0x5174A8, 0.2619: 0x2B5D9F,
                0.4048: 0x1D4B8F, 0.4524: 0x10367A, 0.8333: 0x0C347C, 0.881: 0x153B80,
                0.9286: 0x4E78BA, 0.9762: 0x1C4988],
            across: stops![0.0238: 0x173670, 0.0714: 0x284F91, 0.119: 0x1D4781, 0.1667: 0x153B80,
                0.3571: 0x13387C, 0.4048: 0x14397E, 0.4524: 0x275295, 0.5: 0x245192,
                0.5476: 0x1C4982, 0.6429: 0x14397E, 0.6905: 0x184280, 0.8333: 0x153B80,
                0.9286: 0x284F91, 0.9762: 0x0E2C64],
            mark: Some(Color::rgb(0x78, 0x9F, 0xD4)),
            ..Face::BLANK
        },
        inactive: Face {
            rim: Color::rgb(0x4D, 0x73, 0xC3),
            down: stops![0.0238: 0x285B94, 0.0714: 0xAECBE7, 0.1667: 0x628BC7, 0.3571: 0x3E7CC6,
                0.4524: 0x3B7DCB, 0.5476: 0x4A8CDA, 0.5952: 0x649EE2, 0.881: 0x83B4E6,
                0.9286: 0x9EC2EA, 0.9762: 0x4D73C3],
            across: stops![0.0238: 0x3D6EAC, 0.0714: 0x83A9DA, 0.119: 0x628BD8, 0.2619: 0x628CD6,
                0.3095: 0x69A1DA, 0.3571: 0x6CA3DD, 0.4048: 0x669FDD, 0.4524: 0x598BCF,
                0.5: 0x628BCB, 0.5476: 0x71A6E3, 0.6429: 0x75A9E2, 0.6905: 0x71A7E1,
                0.7381: 0x628CD6, 0.881: 0x628CD8, 0.9286: 0x83A9DA, 0.9762: 0x3E70AD],
            mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
            ..Face::BLANK
        },
    },
    task_pane: Face {
        inner: Color::rgb(0x5A, 0x88, 0xD2),
        down: stops![ramps::TASK_PANE_NORMAL_DOWN; 0x62A0E8, 0x5372BE],
        ..Face::BLANK
    },
    task_group_header: Face {
        rim: Color::rgb(0x2A, 0x4D, 0xAB),
        down: stops![0.0217: 0x2A4DAB, 0.0652: 0x97C7F0, 0.1087: 0x80BFED, 0.1957: 0x74B5EA,
            0.2826: 0x6BA7E8, 0.413: 0x63A1E9, 0.4565: 0x5B99E2, 0.5: 0x649ADD, 0.5435: 0x3980D2,
            0.9783: 0x315FB7],
        across: stops![0.0027: 0x2A4DAB, 0.0081: 0x3A80D2, 0.9919: 0x3A80D2, 0.9973: 0x2A4DAB],
        ..Face::BLANK
    },
    task_group_body: Face {
        rim: Color::rgb(0x2A, 0x4D, 0xAB),
        across: stops![ramps::TASK_GROUP_BODY_NORMAL_ACROSS; 0x2A4DAB, 0xFFFFFF, 0x2A4DAB],
        ..Face::BLANK
    },
    task_collapse: Face {
        rim: Color::rgb(0x2A, 0x4D, 0xAB),
        inner: Color::rgb(0x32, 0x61, 0xBB),
        mark: Some(Color::rgb(0xBB, 0xCE, 0xF2)),
        ..Face::BLANK
    },
    task_collapse_hot: Face {
        rim: Color::rgb(0x2A, 0x4D, 0xAB),
        inner: Color::rgb(0x32, 0x61, 0xBB),
        mark: Some(Color::rgb(0xFF, 0xFF, 0xFF)),
        ..Face::BLANK
    },
    tray_arrow: ArrowRecipe {
        radius: 9.5,
        rim_width: 2.0,
        rim: [Color::rgb(0xA0, 0xC4, 0xEC), Color::rgb(0xD8, 0xE6, 0xF8)],
        rim_axis: (0.53, -0.85),
        shading: Shading::Banded {
            ring: Some(6.5),
            gloss: (4.6, 1.6, -5.6),
            glow: (5.0, 2.5, 5.2),
        },
        chevron: FINE,
        states: [
            banded([0xF2F6FA, 0xD0DCEE], 0xFFFFFF, 0xE4ECFA, 0xA6BEE0, 0x4A7ECC, 0x34557F),
            banded([0xE4EAF4, 0xA8BFE0], 0xFFFFFF, 0xC8DCF6, 0x00109A, 0x0020A0, 0x1A4584),
            banded([0xD0D6DE, 0x90A6C4], 0xEAEAE6, 0xB0C0D8, 0x001C90, 0x002090, 0x1A3E78),
        ],
    },
    start_menu: StartMenu {
        band: stops![0.0: 0xA4CDF3, 0.08: 0x84BDEC, 0.5: 0x4C8AD8, 0.92: 0x3263BC, 1.0: 0x24479A],
        edge: Color::rgb(0x3A, 0x6C, 0xC2),
        accent: Color::rgb(0xF4, 0xAA, 0x52),
        band_ink: Color::rgb(0xFF, 0xFF, 0xFF),
        band_shadow: Color::rgb(0x1D, 0x3A, 0x7C),
        places: Color::rgb(0xDD, 0xEB, 0xFA),
        places_edge: Color::rgb(0x9D, 0xC0, 0xEC),
        places_ink: Color::rgb(0x14, 0x3A, 0x80),
        rule: Color::rgb(0xD5, 0xDA, 0xE3),
    },
    welcome_band: Color::rgb(0x18, 0x2F, 0x70),
    welcome_field: Color::rgb(0x39, 0x64, 0xAF),
    welcome_glow: Color::rgb(0x23, 0x74, 0xD4),
    welcome_rule: Color::rgb(0xCB, 0xE2, 0xF8),
    welcome_tile_hot: Color::rgb(0x3A, 0x74, 0xCC),
    welcome_tile_frame: Color::rgb(0xFF, 0xFF, 0xFF),
    ..OBSIDIAN
};
