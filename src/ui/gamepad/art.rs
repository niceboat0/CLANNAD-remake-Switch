//! Atlas coordinates for the approved Xbox and DualShock 4 line drawings.
use super::Button;
use crate::render::Rect;

#[derive(Clone, Copy)]
pub(super) struct Sprite {
    pub bounds: Rect,
    pub uv: Rect,
}
pub(super) struct Key {
    pub button: Button,
    pub sprite: Sprite,
    pub label: Option<[f32; 3]>,
}
pub(super) struct Diagram {
    pub base: Sprite,
    pub keys: [Key; 12],
}

pub(super) const XBOX: Diagram = Diagram {
    base: Sprite {
        bounds: [0., -15., 584., 415.],
        uv: [0.000000, 0.000000, 0.570312, 0.405273],
    },
    keys: [
        Key {
            button: Button::LeftTrigger,
            sprite: Sprite {
                bounds: [80., -2.280000, 125., 46.280000],
                uv: [0.574219, 0.000000, 0.122070, 0.045410],
            },
            label: Some([139., 12., 12.]),
        },
        Key {
            button: Button::RightTrigger,
            sprite: Sprite {
                bounds: [373., -2.280000, 125., 46.280000],
                uv: [0.700195, 0.000000, 0.122070, 0.045410],
            },
            label: Some([439., 12., 12.]),
        },
        Key {
            button: Button::LeftShoulder,
            sprite: Sprite {
                bounds: [80., -1.680000, 136., 50.470000],
                uv: [0.826172, 0.000000, 0.132812, 0.049316],
            },
            label: Some([147., 37., 12.]),
        },
        Key {
            button: Button::RightShoulder,
            sprite: Sprite {
                bounds: [362., -1.680000, 136., 50.470000],
                uv: [0.574219, 0.053223, 0.132812, 0.049316],
            },
            label: Some([431., 37., 12.]),
        },
        Key {
            button: Button::LeftStick,
            sprite: Sprite {
                bounds: [108., 76., 86., 86.],
                uv: [0.710938, 0.053223, 0.083984, 0.083984],
            },
            label: None,
        },
        Key {
            button: Button::RightStick,
            sprite: Sprite {
                bounds: [312., 166., 86., 86.],
                uv: [0.798828, 0.053223, 0.083984, 0.083984],
            },
            label: None,
        },
        Key {
            button: Button::North,
            sprite: Sprite {
                bounds: [402.500000, 69.500000, 37., 37.],
                uv: [0.886719, 0.053223, 0.036133, 0.036133],
            },
            label: Some([421., 88., 17.]),
        },
        Key {
            button: Button::West,
            sprite: Sprite {
                bounds: [366.500000, 105.500000, 37., 37.],
                uv: [0.926758, 0.053223, 0.036133, 0.036133],
            },
            label: Some([385., 124., 17.]),
        },
        Key {
            button: Button::East,
            sprite: Sprite {
                bounds: [438.500000, 105.500000, 37., 37.],
                uv: [0.574219, 0.141113, 0.036133, 0.036133],
            },
            label: Some([457., 124., 17.]),
        },
        Key {
            button: Button::South,
            sprite: Sprite {
                bounds: [402.500000, 141.500000, 37., 37.],
                uv: [0.614258, 0.141113, 0.036133, 0.036133],
            },
            label: Some([421., 160., 17.]),
        },
        Key {
            button: Button::View,
            sprite: Sprite {
                bounds: [233.500000, 102.500000, 31., 31.],
                uv: [0.654297, 0.141113, 0.030273, 0.030273],
            },
            label: None,
        },
        Key {
            button: Button::Menu,
            sprite: Sprite {
                bounds: [310.500000, 102.500000, 31., 31.],
                uv: [0.688477, 0.141113, 0.030273, 0.030273],
            },
            label: None,
        },
    ],
};

pub(super) const PLAYSTATION: Diagram = Diagram {
    base: Sprite {
        bounds: [0., -15., 584., 390.],
        uv: [0.000000, 0.409180, 0.570312, 0.380859],
    },
    keys: [
        Key {
            button: Button::LeftTrigger,
            sprite: Sprite {
                bounds: [63., -2.740000, 104., 36.740000],
                uv: [0.722656, 0.141113, 0.101562, 0.036133],
            },
            label: Some([111., 13., 12.]),
        },
        Key {
            button: Button::RightTrigger,
            sprite: Sprite {
                bounds: [417., -2.740000, 104., 36.740000],
                uv: [0.828125, 0.141113, 0.101562, 0.036133],
            },
            label: Some([473., 13., 12.]),
        },
        Key {
            button: Button::LeftStick,
            sprite: Sprite {
                bounds: [161., 138., 86., 86.],
                uv: [0.574219, 0.181152, 0.083984, 0.083984],
            },
            label: None,
        },
        Key {
            button: Button::RightStick,
            sprite: Sprite {
                bounds: [337., 138., 86., 86.],
                uv: [0.662109, 0.181152, 0.083984, 0.083984],
            },
            label: None,
        },
        Key {
            button: Button::North,
            sprite: Sprite {
                bounds: [447., 39., 38., 38.],
                uv: [0.750000, 0.181152, 0.037109, 0.037109],
            },
            label: Some([466., 58., 17.]),
        },
        Key {
            button: Button::West,
            sprite: Sprite {
                bounds: [407., 79., 38., 38.],
                uv: [0.791016, 0.181152, 0.037109, 0.037109],
            },
            label: Some([426., 98., 17.]),
        },
        Key {
            button: Button::East,
            sprite: Sprite {
                bounds: [487., 79., 38., 38.],
                uv: [0.832031, 0.181152, 0.037109, 0.037109],
            },
            label: Some([506., 98., 17.]),
        },
        Key {
            button: Button::South,
            sprite: Sprite {
                bounds: [447., 119., 38., 38.],
                uv: [0.873047, 0.181152, 0.037109, 0.037109],
            },
            label: Some([466., 138., 17.]),
        },
        Key {
            button: Button::View,
            sprite: Sprite {
                bounds: [218.950000, 96.490000, 36.090000, 35.010000],
                uv: [0.914062, 0.181152, 0.035645, 0.034668],
            },
            label: Some([237., 107., 10.]),
        },
        Key {
            button: Button::Menu,
            sprite: Sprite {
                bounds: [323.590000, 96.490000, 47.560000, 35.010000],
                uv: [0.574219, 0.269043, 0.046875, 0.034668],
            },
            label: Some([347., 107., 10.]),
        },
        Key {
            button: Button::LeftShoulder,
            sprite: Sprite {
                bounds: [58., 6.440000, 105., 44.560000],
                uv: [0.625000, 0.269043, 0.102539, 0.043945],
            },
            label: Some([111., 28., 12.]),
        },
        Key {
            button: Button::RightShoulder,
            sprite: Sprite {
                bounds: [421., 6.440000, 105., 44.560000],
                uv: [0.731445, 0.269043, 0.102539, 0.043945],
            },
            label: Some([473., 28., 12.]),
        },
    ],
};
