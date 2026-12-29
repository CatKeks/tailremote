// TailRemote Native Studio Shell — Stereo dBFS Peak / RMS Audio Metering
// Licensed under GNU AGPL-3.0 (see repository root LICENSE).

pub const DBFS_FLOOR: f32 = -72.0;
pub const METER_BUCKETS: u8 = 48;

#[derive(Clone, Copy, Debug)]
pub struct StereoMeterState {
    pub peak_l_db: f32,
    pub peak_r_db: f32,
    pub rms_l_db: f32,
    pub rms_r_db: f32,
    pub hold_l_db: f32,
    pub hold_r_db: f32,
    last_bucket_l: u8,
    last_bucket_r: u8,
}

impl Default for StereoMeterState {
    fn default() -> Self {
        Self {
            peak_l_db: DBFS_FLOOR,
            peak_r_db: DBFS_FLOOR,
            rms_l_db: DBFS_FLOOR,
            rms_r_db: DBFS_FLOOR,
            hold_l_db: DBFS_FLOOR,
            hold_r_db: DBFS_FLOOR,
            last_bucket_l: 0,
            last_bucket_r: 0,
        }
    }
}

impl StereoMeterState {
    pub fn reset(&mut self) -> bool {
        let changed = self.last_bucket_l != 0 || self.last_bucket_r != 0;
        *self = Self::default();
        changed
    }

    /// Updates peak/RMS levels with gentle release ballistics; returns true only
    /// if a quantized visual bar bucket changed (avoids redundant UI repaints).
    pub fn update_levels(&mut self, peak_l_db: f32, peak_r_db: f32, rms_l_db: f32, rms_r_db: f32) -> bool {
        self.peak_l_db = smooth_ballistic(self.peak_l_db, peak_l_db, 4.5);
        self.peak_r_db = smooth_ballistic(self.peak_r_db, peak_r_db, 4.5);
        self.rms_l_db = smooth_ballistic(self.rms_l_db, rms_l_db, 3.5);
        self.rms_r_db = smooth_ballistic(self.rms_r_db, rms_r_db, 3.5);
        self.hold_l_db = smooth_ballistic(self.hold_l_db, peak_l_db, 1.2);
        self.hold_r_db = smooth_ballistic(self.hold_r_db, peak_r_db, 1.2);

        let bl = db_to_bucket(self.peak_l_db);
        let br = db_to_bucket(self.peak_r_db);
        let changed = bl != self.last_bucket_l || br != self.last_bucket_r;
        self.last_bucket_l = bl;
        self.last_bucket_r = br;
        changed
    }

    pub fn decay_tick(&mut self) -> bool {
        self.update_levels(DBFS_FLOOR, DBFS_FLOOR, DBFS_FLOOR, DBFS_FLOOR)
    }

    pub fn norm_l(&self) -> f32 {
        db_to_norm(self.peak_l_db)
    }

    pub fn norm_r(&self) -> f32 {
        db_to_norm(self.peak_r_db)
    }
}

pub fn linear_to_dbfs(amp: f32) -> f32 {
    if amp <= 1e-6 {
        DBFS_FLOOR
    } else {
        (20.0 * amp.log10()).clamp(DBFS_FLOOR, 0.0)
    }
}

pub fn db_to_linear(db: f32) -> f32 {
    if db <= -59.5 {
        0.0
    } else {
        10.0f32.powf(db / 20.0)
    }
}

pub fn db_to_norm(db: f32) -> f32 {
    ((db - DBFS_FLOOR) / (0.0 - DBFS_FLOOR)).clamp(0.0, 1.0)
}

pub fn db_to_bucket(db: f32) -> u8 {
    (db_to_norm(db) * (METER_BUCKETS as f32)).round() as u8
}

fn smooth_ballistic(prev: f32, target: f32, decay_db: f32) -> f32 {
    let clamped = target.clamp(DBFS_FLOOR, 0.0);
    if clamped >= prev {
        clamped
    } else {
        (prev - decay_db).max(clamped).max(DBFS_FLOOR)
    }
}

/// Computes stereo peak & RMS dBFS directly from interleaved PCM stereo bytes
/// (16-bit S16LE or 24-bit packed S24LE), applying optional linear gain scaling.
pub fn measure_pcm_stereo_dbfs(pcm_bytes: &[u8], bit_depth: u16, gain_linear: f32) -> (f32, f32, f32, f32) {
    if pcm_bytes.is_empty() || gain_linear <= 0.0 {
        return (DBFS_FLOOR, DBFS_FLOOR, DBFS_FLOOR, DBFS_FLOOR);
    }

    let mut peak_l: f32 = 0.0;
    let mut peak_r: f32 = 0.0;
    let mut sum_sq_l: f64 = 0.0;
    let mut sum_sq_r: f64 = 0.0;
    let mut frames: usize = 0;

    match bit_depth {
        16 => {
            for frame in pcm_bytes.chunks_exact(4) {
                let l = (i16::from_le_bytes([frame[0], frame[1]]) as f32 / 32768.0) * gain_linear;
                let r = (i16::from_le_bytes([frame[2], frame[3]]) as f32 / 32768.0) * gain_linear;
                peak_l = peak_l.max(l.abs());
                peak_r = peak_r.max(r.abs());
                sum_sq_l += (l as f64) * (l as f64);
                sum_sq_r += (r as f64) * (r as f64);
                frames += 1;
            }
        }
        24 => {
            for frame in pcm_bytes.chunks_exact(6) {
                let sl = sign_extend_24(frame[0], frame[1], frame[2]);
                let sr = sign_extend_24(frame[3], frame[4], frame[5]);
                let l = (sl as f32 / 8388608.0) * gain_linear;
                let r = (sr as f32 / 8388608.0) * gain_linear;
                peak_l = peak_l.max(l.abs());
                peak_r = peak_r.max(r.abs());
                sum_sq_l += (l as f64) * (l as f64);
                sum_sq_r += (r as f64) * (r as f64);
                frames += 1;
            }
        }
        _ => return (DBFS_FLOOR, DBFS_FLOOR, DBFS_FLOOR, DBFS_FLOOR),
    }

    if frames == 0 {
        return (DBFS_FLOOR, DBFS_FLOOR, DBFS_FLOOR, DBFS_FLOOR);
    }

    let rms_l = (sum_sq_l / frames as f64).sqrt() as f32;
    let rms_r = (sum_sq_r / frames as f64).sqrt() as f32;
    (
        linear_to_dbfs(peak_l),
        linear_to_dbfs(peak_r),
        linear_to_dbfs(rms_l),
        linear_to_dbfs(rms_r),
    )
}

/// Scales interleaved stereo 16-bit or 24-bit PCM samples in-place for live
/// Music/DAW gain & mute control before submitting to the C ABI DLL.
pub fn apply_gain_pcm_in_place(pcm_bytes: &mut [u8], bit_depth: u16, gain_linear: f32) {
    if (gain_linear - 1.0).abs() < 1e-4 {
        return;
    }
    if gain_linear <= 1e-6 {
        pcm_bytes.fill(0);
        return;
    }
    match bit_depth {
        16 => {
            for sample in pcm_bytes.chunks_exact_mut(2) {
                let s = i16::from_le_bytes([sample[0], sample[1]]) as f32 * gain_linear;
                let clamped = s.round().clamp(-32768.0, 32767.0) as i16;
                let out = clamped.to_le_bytes();
                sample[0] = out[0];
                sample[1] = out[1];
            }
        }
        24 => {
            for sample in pcm_bytes.chunks_exact_mut(3) {
                let s = sign_extend_24(sample[0], sample[1], sample[2]) as f32 * gain_linear;
                let clamped = s.round().clamp(-8388608.0, 8388607.0) as i32;
                let u = clamped as u32;
                sample[0] = (u & 0xFF) as u8;
                sample[1] = ((u >> 8) & 0xFF) as u8;
                sample[2] = ((u >> 16) & 0xFF) as u8;
            }
        }
        _ => {}
    }
}

#[inline]
fn sign_extend_24(b0: u8, b1: u8, b2: u8) -> i32 {
    let mut v = (b0 as i32) | ((b1 as i32) << 8) | ((b2 as i32) << 16);
    if (v & 0x0080_0000) != 0 {
        v |= !0x00FF_FFFF;
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_16bit_and_24bit_dbfs_accuracy() {
        // -18.06 dBFS square wave (~0.125 amplitude)
        let amp16 = (0.125 * 32767.0) as i16;
        let mut buf16 = Vec::new();
        for _ in 0..100 {
            buf16.extend_from_slice(&amp16.to_le_bytes());
            buf16.extend_from_slice(&(-amp16).to_le_bytes());
        }
        let (pl, pr, rl, rr) = measure_pcm_stereo_dbfs(&buf16, 16, 1.0);
        assert!((pl - (-18.06)).abs() < 0.2, "expected ~-18.06 dBFS, got {pl}");
        assert!((pr - (-18.06)).abs() < 0.2);
        assert!((rl - (-18.06)).abs() < 0.2);
        assert!((rr - (-18.06)).abs() < 0.2);

        // 24-bit -6.02 dBFS (~0.5 amplitude)
        let amp24 = 4_194_304i32; // 0.5 * 2^23
        let mut buf24 = Vec::new();
        for _ in 0..100 {
            let u = amp24 as u32;
            buf24.extend_from_slice(&[(u & 0xFF) as u8, ((u >> 8) & 0xFF) as u8, ((u >> 16) & 0xFF) as u8]);
            let un = (-amp24) as u32;
            buf24.extend_from_slice(&[(un & 0xFF) as u8, ((un >> 8) & 0xFF) as u8, ((un >> 16) & 0xFF) as u8]);
        }
        let (pl24, pr24, _, _) = measure_pcm_stereo_dbfs(&buf24, 24, 1.0);
        assert!((pl24 - (-6.02)).abs() < 0.2, "expected ~-6.02 dBFS, got {pl24}");
        assert!((pr24 - (-6.02)).abs() < 0.2);
    }

    #[test]
    fn test_mute_zeroes_pcm_in_place() {
        let mut buf = vec![0x12, 0x34, 0x56, 0x78];
        apply_gain_pcm_in_place(&mut buf, 16, 0.0);
        assert_eq!(buf, vec![0, 0, 0, 0]);
    }
}
