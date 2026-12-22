use crate::compositor::CompositorBackend;

#[derive(Debug, Clone)]
pub struct ZoomController {
    current: f64,
    step: f64,
    max: f64,
}

impl ZoomController {
    pub fn new(step: f64, max: f64) -> Self {
        Self {
            current: 1.0,
            step: step.clamp(1.05, 3.0),
            max: max.clamp(1.5, 20.0),
        }
    }

    pub fn current(&self) -> f64 {
        self.current
    }

    pub fn sync_from(&mut self, backend: &dyn CompositorBackend) {
        if let Some(val) = backend.get_zoom() {
            self.current = val.clamp(1.0, self.max);
        }
    }

    pub fn next_in(&mut self) -> f64 {
        self.current = (self.current * self.step).min(self.max);
        self.current
    }

    pub fn next_out(&mut self) -> f64 {
        let next = self.current / self.step;
        self.current = if next < 1.03 { 1.0 } else { next };
        self.current
    }

    pub fn reset(&mut self) -> f64 {
        self.current = 1.0;
        self.current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_steps_monotonic_clamp_and_snap() {
        let mut z = ZoomController::new(1.18, 2.0);
        assert_eq!(z.current(), 1.0);
        let a = z.next_in();
        assert!((a - 1.18).abs() < 1e-6);
        let b = z.next_in();
        assert!(b > a);
        for _ in 0..10 {
            z.next_in();
        }
        assert_eq!(z.current(), 2.0);

        let r = z.reset();
        assert_eq!(r, 1.0);

        z.next_in();
        let back = z.next_out();
        assert_eq!(back, 1.0);
    }
}
