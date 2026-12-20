//! Small 3D math: Vec3 + column-major Mat4.
//!
//! World convention (AE-like): x right, y down, z into the screen
//! (away from the default camera). A 2D layer lives at z = 0; the
//! default camera sits at z = -zoom looking along +z, where
//! zoom = focal_mm / 36 * comp_width (36mm film back), so a layer at
//! z = 0 renders at exactly its authored pixel size.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const ZERO: Vec3 = Vec3 {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Vec3 { x, y, z }
    }
    pub fn add(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
    pub fn sub(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
    pub fn scale(self, s: f64) -> Vec3 {
        Vec3::new(self.x * s, self.y * s, self.z * s)
    }
    pub fn dot(self, o: Vec3) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn cross(self, o: Vec3) -> Vec3 {
        Vec3::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
    pub fn length(self) -> f64 {
        self.dot(self).sqrt()
    }
    pub fn normalize(self) -> Vec3 {
        let l = self.length();
        if l < 1e-12 {
            Vec3::ZERO
        } else {
            self.scale(1.0 / l)
        }
    }
}

/// Column-major 4x4: `m[col * 4 + row]`, transforms column vectors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mat4 {
    pub m: [f64; 16],
}

impl Mat4 {
    pub fn identity() -> Mat4 {
        let mut m = [0.0; 16];
        m[0] = 1.0;
        m[5] = 1.0;
        m[10] = 1.0;
        m[15] = 1.0;
        Mat4 { m }
    }

    pub fn translation(t: Vec3) -> Mat4 {
        let mut r = Mat4::identity();
        r.m[12] = t.x;
        r.m[13] = t.y;
        r.m[14] = t.z;
        r
    }

    pub fn scaling(s: Vec3) -> Mat4 {
        let mut r = Mat4::identity();
        r.m[0] = s.x;
        r.m[5] = s.y;
        r.m[10] = s.z;
        r
    }

    pub fn rotation_x(deg: f64) -> Mat4 {
        let (s, c) = deg.to_radians().sin_cos();
        let mut r = Mat4::identity();
        r.m[5] = c;
        r.m[6] = s;
        r.m[9] = -s;
        r.m[10] = c;
        r
    }

    pub fn rotation_y(deg: f64) -> Mat4 {
        let (s, c) = deg.to_radians().sin_cos();
        let mut r = Mat4::identity();
        r.m[0] = c;
        r.m[2] = -s;
        r.m[8] = s;
        r.m[10] = c;
        r
    }

    pub fn rotation_z(deg: f64) -> Mat4 {
        let (s, c) = deg.to_radians().sin_cos();
        let mut r = Mat4::identity();
        r.m[0] = c;
        r.m[1] = s;
        r.m[4] = -s;
        r.m[5] = c;
        r
    }

    /// AE transform order: T(position) * Rz * Ry * Rx * S * T(-anchor).
    pub fn compose(position: Vec3, rotation_deg: Vec3, scale: Vec3, anchor: Vec3) -> Mat4 {
        Mat4::translation(position)
            .mul(Mat4::rotation_z(rotation_deg.z))
            .mul(Mat4::rotation_y(rotation_deg.y))
            .mul(Mat4::rotation_x(rotation_deg.x))
            .mul(Mat4::scaling(scale))
            .mul(Mat4::translation(anchor.scale(-1.0)))
    }

    pub fn mul(self, o: Mat4) -> Mat4 {
        let mut r = [0.0; 16];
        for col in 0..4 {
            for row in 0..4 {
                let mut sum = 0.0;
                for k in 0..4 {
                    sum += self.m[k * 4 + row] * o.m[col * 4 + k];
                }
                r[col * 4 + row] = sum;
            }
        }
        Mat4 { m: r }
    }

    pub fn transform_point(self, p: Vec3) -> Vec3 {
        let x = self.m[0] * p.x + self.m[4] * p.y + self.m[8] * p.z + self.m[12];
        let y = self.m[1] * p.x + self.m[5] * p.y + self.m[9] * p.z + self.m[13];
        let z = self.m[2] * p.x + self.m[6] * p.y + self.m[10] * p.z + self.m[14];
        let w = self.m[3] * p.x + self.m[7] * p.y + self.m[11] * p.z + self.m[15];
        if w.abs() > 1e-12 && (w - 1.0).abs() > 1e-12 {
            Vec3::new(x / w, y / w, z / w)
        } else {
            Vec3::new(x, y, z)
        }
    }

    /// Rotation part only (for camera orientation from a parent chain).
    pub fn basis_x(self) -> Vec3 {
        Vec3::new(self.m[0], self.m[1], self.m[2])
    }
    pub fn basis_y(self) -> Vec3 {
        Vec3::new(self.m[4], self.m[5], self.m[6])
    }
    pub fn basis_z(self) -> Vec3 {
        Vec3::new(self.m[8], self.m[9], self.m[10])
    }
    pub fn origin(self) -> Vec3 {
        Vec3::new(self.m[12], self.m[13], self.m[14])
    }
}

/// Camera basis in world space. `right`/`up`/`forward` are unit
/// vectors; screen x grows along `right`, screen y grows along `-up`.
#[derive(Debug, Clone, Copy)]
pub struct CameraBasis {
    pub position: Vec3,
    pub right: Vec3,
    pub up: Vec3,
    pub forward: Vec3,
    /// Focal length in pixels (zoom).
    pub zoom: f64,
}

impl CameraBasis {
    /// Build from position + point of interest (AE two-node camera).
    /// `roll_deg` rotates around the forward axis.
    pub fn look_at(position: Vec3, target: Vec3, roll_deg: f64, zoom: f64) -> CameraBasis {
        let forward = target.sub(position).normalize();
        let forward = if forward.length() < 0.5 {
            Vec3::new(0.0, 0.0, 1.0)
        } else {
            forward
        };
        // Screen up is -y in world space.
        let mut right = forward.cross(Vec3::new(0.0, -1.0, 0.0));
        if right.length() < 1e-6 {
            right = Vec3::new(1.0, 0.0, 0.0);
        }
        let right = right.normalize();
        let up = right.cross(forward).normalize();
        let (right, up) = apply_roll(right, up, roll_deg);
        CameraBasis {
            position,
            right,
            up,
            forward,
            zoom,
        }
    }

    /// Build from position + Euler rotation (one-node camera). The
    /// rotation matrix maps camera-local axes to world: local +x is
    /// screen right, local +y is screen down, local +z is forward.
    pub fn from_rotation(position: Vec3, rotation_deg: Vec3, zoom: f64) -> CameraBasis {
        let r = Mat4::rotation_z(rotation_deg.z)
            .mul(Mat4::rotation_y(rotation_deg.y))
            .mul(Mat4::rotation_x(rotation_deg.x));
        CameraBasis {
            position,
            right: r.basis_x().normalize(),
            up: r.basis_y().normalize().scale(-1.0),
            forward: r.basis_z().normalize(),
            zoom,
        }
    }

    /// World point -> camera space: x right, y down, z depth in
    /// front of the camera (positive = visible).
    pub fn to_camera(&self, p: Vec3) -> Vec3 {
        let d = p.sub(self.position);
        Vec3::new(d.dot(self.right), -d.dot(self.up), d.dot(self.forward))
    }

    /// Camera-space point -> comp pixel coordinates.
    pub fn project(&self, cam: Vec3, comp_w: f64, comp_h: f64) -> (f64, f64) {
        let z = cam.z.max(1e-6);
        (
            comp_w / 2.0 + cam.x * self.zoom / z,
            comp_h / 2.0 + cam.y * self.zoom / z,
        )
    }

    pub fn project_world(&self, p: Vec3, comp_w: f64, comp_h: f64) -> (f64, f64, f64) {
        let cam = self.to_camera(p);
        let (x, y) = self.project(cam, comp_w, comp_h);
        (x, y, cam.z)
    }
}

fn apply_roll(right: Vec3, up: Vec3, roll_deg: f64) -> (Vec3, Vec3) {
    if roll_deg.abs() < 1e-9 {
        return (right, up);
    }
    let (s, c) = roll_deg.to_radians().sin_cos();
    (
        right.scale(c).add(up.scale(s)),
        up.scale(c).add(right.scale(-s)),
    )
}

/// AE zoom (focal length in px) for a 36mm film back.
pub fn zoom_for_focal(focal_mm: f64, comp_width: f64) -> f64 {
    focal_mm / 36.0 * comp_width
}
