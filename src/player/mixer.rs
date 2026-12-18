//! Software volume with a curve that can change while playing (librespot's
//! own soft mixer fixes its curve when it's created).

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU16, Ordering};

use librespot_core::Error;
use librespot_playback::mixer::{Mixer, MixerConfig, VolumeGetter};

use crate::config::VolumeCurve;

static CURVE: AtomicU8 = AtomicU8::new(0);

/// Change the volume curve for every mixer, effective immediately.
pub fn set_curve(c: VolumeCurve) {
    CURVE.store(
        VolumeCurve::ALL.iter().position(|x| *x == c).unwrap_or(0) as u8,
        Ordering::Relaxed,
    );
}

fn curve() -> VolumeCurve {
    VolumeCurve::ALL
        .get(CURVE.load(Ordering::Relaxed) as usize)
        .copied()
        .unwrap_or_default()
}

/// Volume as Spotify sees it (0..=u16::MAX, the slider position).
pub struct CurveMixer {
    volume: Arc<AtomicU16>,
}

impl CurveMixer {
    pub fn new(initial: u16) -> Self {
        Self {
            volume: Arc::new(AtomicU16::new(initial)),
        }
    }
}

impl Mixer for CurveMixer {
    fn open(_: MixerConfig) -> Result<Self, Error> {
        Ok(Self::new(u16::MAX / 2))
    }

    fn volume(&self) -> u16 {
        self.volume.load(Ordering::Relaxed)
    }

    fn set_volume(&self, volume: u16) {
        self.volume.store(volume, Ordering::Relaxed);
    }

    fn get_soft_volume(&self) -> Box<dyn VolumeGetter + Send> {
        Box::new(Getter(self.volume.clone()))
    }
}

struct Getter(Arc<AtomicU16>);

impl VolumeGetter for Getter {
    #[inline]
    fn attenuation_factor(&self) -> f64 {
        curve().gain(self.0.load(Ordering::Relaxed) as f64 / u16::MAX as f64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_are_monotonic_and_bounded() {
        for c in VolumeCurve::ALL {
            assert_eq!(c.gain(0.0), 0.0);
            assert!((c.gain(1.0) - 1.0).abs() < 1e-9, "{c:?}");
            let mut last = 0.0;
            for i in 1..=100 {
                let g = c.gain(i as f64 / 100.0);
                assert!(g > last, "{c:?} at {i}");
                last = g;
            }
        }
        // Natural: half-way is about -12 dB, far louder than the old -30 dB.
        let db = |g: f64| 20.0 * g.log10();
        assert!((db(VolumeCurve::Natural.gain(0.5)) + 12.04).abs() < 0.1);
        assert!((db(VolumeCurve::Steep.gain(0.5)) + 30.0).abs() < 0.1);
    }
}
