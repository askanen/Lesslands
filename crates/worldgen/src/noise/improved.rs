use crate::math::{floor_int, lerp3, smoothstep};
use crate::rng::RandomSource;

const GRADIENT: [[f64; 3]; 16] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
    [1.0, 1.0, 0.0],
    [0.0, -1.0, 1.0],
    [-1.0, 1.0, 0.0],
    [0.0, -1.0, -1.0],
];

fn grad_dot(hash: i32, x: f64, y: f64, z: f64) -> f64 {
    let g = GRADIENT
        .get((hash & 15) as usize)
        .copied()
        .unwrap_or([0.0; 3]);
    g[0] * x + g[1] * y + g[2] * z
}

#[derive(Debug, Clone, PartialEq)]
pub struct ImprovedNoise {
    pub xo: f64,
    pub yo: f64,
    pub zo: f64,
    p: [u8; 256],
}

impl ImprovedNoise {
    pub fn new(random: &mut impl RandomSource) -> Self {
        let xo = random.next_double() * 256.0;
        let yo = random.next_double() * 256.0;
        let zo = random.next_double() * 256.0;
        let mut p = [0u8; 256];
        for (i, slot) in p.iter_mut().enumerate() {
            *slot = i as u8;
        }
        for i in 0..256usize {
            let j = random.next_int_bounded(256 - i as i32) as usize;
            p.swap(i, (i + j).min(255));
        }
        Self { xo, yo, zo, p }
    }

    pub fn permutation(&self) -> &[u8; 256] {
        &self.p
    }

    fn hash(&self, index: i32) -> i32 {
        i32::from(self.p.get((index & 0xff) as usize).copied().unwrap_or(0))
    }

    pub fn sample(&self, x: f64, y: f64, z: f64) -> f64 {
        self.sample_smeared(x, y, z, 0.0, 0.0)
    }

    pub fn sample_smeared(&self, x: f64, y: f64, z: f64, y_scale: f64, y_limit: f64) -> f64 {
        let x = x + self.xo;
        let y = y + self.yo;
        let z = z + self.zo;
        let cx = floor_int(x);
        let cy = floor_int(y);
        let cz = floor_int(z);
        let fx = x - f64::from(cx);
        let fy = y - f64::from(cy);
        let fz = z - f64::from(cz);
        let smear = if y_scale != 0.0 {
            let limit = if y_limit >= 0.0 && y_limit < fy {
                y_limit
            } else {
                fy
            };
            f64::from(floor_int(limit / y_scale + 1.0e-7)) * y_scale
        } else {
            0.0
        };
        self.sample_and_lerp(cx, cy, cz, fx, fy - smear, fz, fy)
    }

    #[allow(clippy::too_many_arguments)]
    fn sample_and_lerp(
        &self,
        cx: i32,
        cy: i32,
        cz: i32,
        fx: f64,
        fy: f64,
        fz: f64,
        fade_y: f64,
    ) -> f64 {
        let a = self.hash(cx);
        let b = self.hash(cx.wrapping_add(1));
        let aa = self.hash(a.wrapping_add(cy));
        let ab = self.hash(a.wrapping_add(cy).wrapping_add(1));
        let ba = self.hash(b.wrapping_add(cy));
        let bb = self.hash(b.wrapping_add(cy).wrapping_add(1));
        let v000 = grad_dot(self.hash(aa.wrapping_add(cz)), fx, fy, fz);
        let v100 = grad_dot(self.hash(ba.wrapping_add(cz)), fx - 1.0, fy, fz);
        let v010 = grad_dot(self.hash(ab.wrapping_add(cz)), fx, fy - 1.0, fz);
        let v110 = grad_dot(self.hash(bb.wrapping_add(cz)), fx - 1.0, fy - 1.0, fz);
        let z1 = cz.wrapping_add(1);
        let v001 = grad_dot(self.hash(aa.wrapping_add(z1)), fx, fy, fz - 1.0);
        let v101 = grad_dot(self.hash(ba.wrapping_add(z1)), fx - 1.0, fy, fz - 1.0);
        let v011 = grad_dot(self.hash(ab.wrapping_add(z1)), fx, fy - 1.0, fz - 1.0);
        let v111 = grad_dot(self.hash(bb.wrapping_add(z1)), fx - 1.0, fy - 1.0, fz - 1.0);
        lerp3(
            smoothstep(fx),
            smoothstep(fade_y),
            smoothstep(fz),
            v000,
            v100,
            v010,
            v110,
            v001,
            v101,
            v011,
            v111,
        )
    }
}
