//! Environment pass for the opening question (FGNG01C). All positions
//! refer to the 1672 × 941 illustration, including when the HD pack is on.
use super::{Frame, StageState};
use crate::render::{H, HILL_ENVIRONMENT_TEXTURE, W};
use std::{f32::consts::TAU, sync::LazyLock};

const PERIOD_MS: u64 = 29_908;
const PERIOD: f32 = PERIOD_MS as f32 / 1000.;
const FPS: f32 = 60.;
const WIDTH: f32 = 1672.;
const HEIGHT: f32 = 941.;
const ATLAS_W: f32 = 1536.;
const ATLAS_H: f32 = 1408.;

pub(super) fn draw(f: &mut Frame, state: &StageState, now: u64) {
    // The original 4:3 artwork has different tree and silhouette positions.
    if f.original_pack.is_some() {
        return;
    }
    let visible = |id: &str| if id == "FGNG01C" { 1. } else { 0. };
    let alpha = if let Some(change) = &state.transition {
        let t = change.progress(now);
        visible(&change.from) * (1. - t) + visible(&change.to) * t
    } else {
        visible(&state.resource)
    };
    if alpha <= 0. {
        return;
    }
    // One clock across lines, pauses, jumps, and both sides of a dissolve.
    let time = (now % PERIOD_MS) as f32 / 1000.;
    for [x, y, u, v, w, h] in CLEAN {
        // Small feathered background tiles cover the stationary petals.
        tile(f, [x, y, u, v, w, h], [1., 1., 1., alpha]);
    }
    light(f, time, alpha);
    for flight in FLIGHTS.iter() {
        flight.draw(f, time, alpha);
    }
}

fn tile(f: &mut Frame, rect: [i32; 6], tint: [f32; 4]) {
    let [x, y, u, v, w, h] = rect.map(|x| x as f32);
    f.image(
        [x * W / WIDTH, y * H / HEIGHT, w * W / WIDTH, h * H / HEIGHT],
        HILL_ENVIRONMENT_TEXTURE,
        tint[3],
    );
    let q = f.quads.last_mut().unwrap();
    q.uv = [u / ATLAS_W, v / ATLAS_H, w / ATLAS_W, h / ATLAS_H];
    q.tint = tint;
    q.bottom_tint = tint;
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

fn wind(t: f32) -> f32 {
    let a = TAU * t / PERIOD;
    0.45 + 0.29 * (4. * a + 0.15).sin()
        + 0.19 * (7. * a - 0.86).sin()
        + 0.10 * (13. * a).cos()
        + 0.057 * (17. * a).sin()
}

fn light(f: &mut Frame, time: f32, opacity: f32) {
    // Static bark masks: a common gust, with a shorter flutter for each gap.
    for (i, &[x, y, u, v, w, h, tree]) in LIGHTS.iter().enumerate() {
        let local = time - (x + w / 2) as f32 * 0.00055 - (y + h / 2) as f32 * 0.0008;
        let t = TAU * local / PERIOD;
        let phase = i as f32 * 2.39996;
        let tree = tree as f32;
        let cluster = (3. * t + tree * 2.12 + 0.48 * (2. * t + tree).sin()).sin();
        let leaf = ((4 + i % 5) as f32 * t + phase + 0.55 * (3. * t + phase).sin()).cos();
        let cover = 0.28 * cluster
            + 0.39 * leaf
            + 0.26 * (wind(local) - 0.45)
            + 0.11 * (9. * t + phase).sin();
        // Linear-light equivalents of the warm bark and sun colours.
        for (rgb, a) in [
            ([0.283, 0.076, 0.026], 0.53 * ease((cover + 0.22) / 0.91)),
            ([1., 0.768, 0.402], 0.35 * ease((-cover - 0.03) / 0.57)),
        ] {
            if a > 0. {
                tile(f, [x, y, u, v, w, h], [rgb[0], rgb[1], rgb[2], opacity * a]);
            }
        }
    }
}

struct Flight {
    depth: usize,
    birth: f32,
    opacity: f32,
    // Projected centre, diameter, tilt, roll, reflected light.
    points: Vec<[f32; 6]>,
}
impl Flight {
    fn draw(&self, f: &mut Frame, time: f32, opacity: f32) {
        let age = (time - self.birth).rem_euclid(PERIOD) * FPS;
        let i = age as usize;
        let Some(next) = self.points.get(i + 1) else {
            return;
        };
        let [x, y, width, tilt, roll, shine] = std::array::from_fn(|k| {
            let a = self.points[i][k];
            a + (next[k] - a) * age.fract()
        });
        let size = width * 96. / 72.;
        if x < -size || x > WIDTH + size || y < -size || y > HEIGHT + size {
            return;
        }
        let fade = ease(age / 32.) * ease((self.points.len() as f32 - age) / 18.);
        let alpha = opacity * self.opacity * fade * (0.85 + 0.15 * shine);
        let [cx, cy] = [x * W / WIDTH, y * H / HEIGHT];
        let side = size * W / WIDTH;
        f.image(
            [cx - side / 2., cy - side / 2., side, side],
            HILL_ENVIRONMENT_TEXTURE,
            alpha,
        );
        let q = f.quads.last_mut().unwrap();
        // Four focus distances × 144 folded-petal views, two pixels of gutter.
        let view = (tilt * 144. / TAU).round() as i32;
        let cell = self.depth * 144 + view.rem_euclid(144) as usize;
        q.uv = [
            (cell % 32 * 48 + 2) as f32 / ATLAS_W,
            (cell / 32 * 48 + 2) as f32 / ATLAS_H,
            44. / ATLAS_W,
            44. / ATLAS_H,
        ];
        q.rotation = roll;
        q.pivot = [cx, cy];
        if self.depth < 2 {
            // The atlas includes half-resolution coverage of the still figure.
            // Only the distant petals need a per-fragment occlusion test.
            let (sin, cos) = roll.sin_cos();
            q.shape = 19.;
            q.overlay_tint = [
                4. + x * 0.5,
                880. + y * 0.5,
                size * cos * 0.5,
                size * sin * 0.5,
            ];
            q.bottom_overlay_tint = q.overlay_tint;
        }
    }
}

// Cache the deterministic trajectories once. Playback just interpolates two
// samples, so the framerate never changes the breeze or the fall speed.
static FLIGHTS: LazyLock<Vec<Flight>> = LazyLock::new(|| {
    let mut rng = Seed(827161);
    let mut flights = Vec::new();
    for (depth, count) in [37, 52, 22, 7].into_iter().enumerate() {
        for j in 0..count {
            let mut birth = PERIOD * (j as f32 + rng.unit()) / count as f32;
            if wind(birth) < 0.4 && rng.unit() < 0.66 {
                birth = (birth + rng.range(1., 2.2)) % PERIOD;
            }
            if let Some(flight) = (0..9).find_map(|_| trace(&mut rng, depth, birth)) {
                flights.push(flight);
            }
        }
    }
    flights
});

struct Seed(u32);
impl Seed {
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 8) as f32 / 16777216.
    }
    fn range(&mut self, a: f32, b: f32) -> f32 {
        a + (b - a) * self.unit()
    }
}

fn trace(rng: &mut Seed, depth: usize, birth: f32) -> Option<Flight> {
    const BRANCHES: [[f32; 2]; 14] = [
        [24., 151.],
        [82., 315.],
        [151., 220.],
        [332., 74.],
        [394., 293.],
        [467., 222.],
        [543., 344.],
        [617., 168.],
        [623., 397.],
        [730., 231.],
        [855., 143.],
        [1409., 90.],
        [1500., 210.],
        [1618., 294.],
    ];
    let front = depth >= 2;
    let distance = [1.68, 1.07, 0.74, 0.50][depth] * rng.range(0.89, 1.08);
    let flutter = rng.range(1.65, 3.7);
    let mass = rng.range(0.75, 1.23);
    let phase = TAU * rng.unit();
    let twist = TAU * rng.unit();
    let spin = if rng.unit() < 0.5 { -1. } else { 1. } * rng.range(0.38, 1.33);
    let start = if front {
        [0., 0.]
    } else {
        BRANCHES[(rng.unit() * BRANCHES.len() as f32) as usize]
    };
    let from_left = rng.unit() < if front { 0.5 } else { 0.28 };
    let above = front || rng.unit() < 0.19;
    let [px, py] = if from_left {
        [-95., rng.range(95., 810.)]
    } else if above {
        [rng.range(-60., 1550.), -80.]
    } else {
        [
            start[0] + rng.range(-50., 50.),
            start[1] + rng.range(-34., 34.),
        ]
    };
    let (mut x, mut y, mut z) = (
        (px - WIDTH / 2.) * distance,
        (py - HEIGHT / 2.) * distance,
        distance,
    );
    let (mut vx, mut vy, mut vz) = (rng.range(6., 48.), rng.range(14., 45.), 0.);
    let width = rng.range(21., 34.) * if depth == 1 { 1.2 } else { 1. };
    let mut points = Vec::new();
    for j in 0..((PERIOD - 0.35) * FPS).ceil() as usize {
        let age = j as f32 / FPS;
        let gust = wind(birth + age - 0.55 - x * 0.00043);
        let a = phase + age * flutter + 0.25 * (age * 1.12 + twist).sin();
        let tilt = twist + age * spin + 1.18 * a.sin() + 0.28 * (a * 1.85).sin();
        let roll = phase * 0.65 + 0.7 * (a * 0.73 + 1.23).sin() + 0.21 * tilt.cos() + 0.29 * gust;
        // A broadside petal catches more air and falls more slowly.
        let drag = tilt.cos().abs();
        let air = 21. + 111. * gust + 19. * (0.9 * age + phase).sin();
        vx += ((air - vx) * (1.6 + drag * 1.4) + 88. * a.sin() + 74. * (2. * tilt).sin())
            / (mass * FPS);
        vy += (202. * mass
            - (1.78 + 1.65 * drag) * vy
            - 78. * gust * (a - 0.54).cos()
            - 36. * a.sin())
            / FPS;
        vz += (0.048 * (a * 0.58).cos() + 0.024 * (2. * tilt).sin()
            - 1.4 * vz
            - 0.62 * (z - distance))
            / FPS;
        x += vx / FPS;
        y += vy / FPS;
        z += vz / FPS;
        let (px, py) = (WIDTH / 2. + x / z, HEIGHT / 2. + y / z);
        // Reject whole foreground paths, so a petal never pops out over the face.
        if front && ((px - 1023.) / 158.).powi(2) + ((py - 441.) / 134.).powi(2) < 1. {
            return None;
        }
        points.push([
            px,
            py,
            width / z,
            tilt,
            roll,
            (tilt - 0.4).cos() * 0.5 + 0.5,
        ]);
        if py > HEIGHT + 96. || px > WIDTH + 129. {
            break;
        }
    }
    if points.len() < 54 {
        return None;
    }
    Some(Flight {
        depth,
        birth,
        opacity: rng.range(0.91, 1.),
        points,
    })
}

// Painting origin, atlas origin and tile size (in pixels). Light tiles also identify the tree.
const CLEAN: [[i32; 6]; 10] = [
    [222, 367, 848, 1218, 100, 54],
    [235, 454, 848, 1277, 68, 46],
    [21, 571, 1202, 987, 118, 72],
    [376, 545, 1023, 1277, 60, 42],
    [458, 576, 1292, 874, 144, 90],
    [707, 659, 1269, 1078, 108, 64],
    [782, 721, 1107, 1078, 100, 68],
    [260, 792, 1325, 987, 118, 72],
    [730, 856, 986, 1153, 96, 60],
    [1397, 685, 848, 874, 154, 108],
];
const LIGHTS: [[i32; 7]; 43] = [
    [337, -9, 1071, 1218, 68, 48, 0],
    [329, 31, 921, 1277, 50, 44, 0],
    [293, 89, 1131, 1277, 42, 36, 0],
    [268, 106, 1390, 1218, 64, 46, 0],
    [264, 138, 1178, 1277, 36, 36, 0],
    [231, 218, 1022, 1078, 80, 68, 0],
    [344, 244, 1488, 1277, 34, 20, 0],
    [360, 223, 1325, 1277, 46, 30, 0],
    [374, 198, 1421, 1277, 62, 24, 0],
    [475, 149, 848, 1328, 56, 18, 0],
    [547, 121, 1219, 1277, 44, 34, 0],
    [171, 272, 1459, 1218, 44, 46, 1],
    [174, 288, 1144, 1218, 62, 48, 1],
    [170, 322, 953, 1218, 40, 52, 1],
    [173, 350, 998, 1218, 68, 50, 1],
    [194, 380, 1087, 1153, 74, 58, 1],
    [168, 422, 1166, 1153, 46, 58, 1],
    [174, 444, 899, 987, 104, 82, 1],
    [182, 501, 976, 1277, 42, 42, 1],
    [172, 521, 1212, 1078, 52, 66, 2],
    [194, 545, 1455, 1078, 78, 60, 2],
    [165, 572, 1109, 987, 88, 74, 2],
    [198, 594, 848, 1078, 100, 70, 2],
    [188, 628, 1441, 874, 84, 86, 2],
    [193, 670, 1193, 874, 94, 90, 2],
    [240, 696, 848, 1153, 68, 60, 2],
    [172, 731, 1108, 874, 80, 96, 2],
    [196, 728, 1007, 874, 96, 100, 2],
    [156, 852, 1008, 987, 96, 82, 2],
    [492, 327, 1268, 1277, 52, 34, 3],
    [501, 351, 1382, 1078, 68, 62, 3],
    [545, 412, 1376, 1277, 40, 28, 3],
    [553, 475, 953, 1078, 64, 70, 3],
    [629, 485, 1088, 1277, 38, 40, 3],
    [612, 521, 921, 1153, 60, 60, 3],
    [577, 559, 1217, 1153, 58, 58, 3],
    [603, 597, 1280, 1153, 54, 58, 3],
    [587, 631, 848, 987, 46, 86, 3],
    [583, 704, 1339, 1153, 66, 56, 3],
    [582, 738, 1410, 1153, 62, 56, 3],
    [579, 784, 1211, 1218, 52, 48, 3],
    [1391, 767, 1268, 1218, 58, 48, 4],
    [1415, 796, 1331, 1218, 54, 48, 4],
];
