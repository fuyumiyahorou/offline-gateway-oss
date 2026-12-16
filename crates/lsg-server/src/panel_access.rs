use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
const IDLE: Duration = Duration::from_secs(900);
#[derive(Default)]
pub struct Sessions(HashMap<String, Instant>);
impl Sessions {
    pub fn authorize(&mut self, token: &str, now: Instant) -> bool {
        self.0.retain(|_, at| now.duration_since(*at) < IDLE);
        if let Some(last) = self.0.get_mut(token) {
            *last = now;
            true
        } else {
            false
        }
    }
    pub fn create(&mut self, now: Instant) -> Option<String> {
        self.0.retain(|_, at| now.duration_since(*at) < IDLE);
        if self.0.len() >= 32 {
            let oldest = self.0.iter().min_by_key(|(_, at)| **at)?.0.clone();
            self.0.remove(&oldest);
        }
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).ok()?;
        let key = URL_SAFE_NO_PAD.encode(bytes);
        self.0.insert(key.clone(), now);
        Some(key)
    }
    pub fn revoke(&mut self, token: &str) {
        self.0.remove(token);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expiry_and_logout() {
        let mut s = Sessions::default();
        let now = Instant::now();
        let a = s.create(now).unwrap();
        let b = s.create(now).unwrap();
        assert_ne!(a, b);
        assert!(s.authorize(&a, now + IDLE / 2));
        assert!(!s.authorize(&b, now + IDLE));
        assert!(s.authorize(&a, now + IDLE));
        s.revoke(&a);
        assert!(!s.authorize(&a, now + IDLE));
    }
}
