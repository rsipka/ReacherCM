use std::collections::HashMap;

/// A native filter must make the same routing decision for a press, auto-repeat
/// and release, even if its modifiers change while the key is held.
#[derive(Default)]
pub(super) struct KeyRoutes(HashMap<usize, bool>);

impl KeyRoutes {
    pub(super) fn native(
        &mut self,
        key: usize,
        release: bool,
        choose: impl FnOnce(&Self) -> bool,
    ) -> bool {
        if release {
            return self.0.remove(&key).unwrap_or_default();
        }
        if let Some(&native) = self.0.get(&key) {
            return native;
        }
        let native = choose(self);
        self.0.insert(key, native);
        native
    }

    #[cfg(any(target_os = "windows", test))]
    pub(super) fn intercepted(&self, key: usize) -> bool {
        self.0.get(&key) == Some(&true)
    }
}

#[cfg(test)]
mod tests {
    use super::KeyRoutes;

    #[test]
    fn keeps_the_initial_route_through_repeat_and_release() {
        let mut routes = KeyRoutes::default();
        for (key, intercepted) in [(0x0f, true), (0x1e, false)] {
            assert_eq!(routes.native(key, false, |_| intercepted), intercepted);
            assert_eq!(routes.intercepted(key), intercepted);
            assert_eq!(routes.native(key, false, |_| !intercepted), intercepted);
            assert_eq!(routes.native(key, true, |_| !intercepted), intercepted);
            assert!(!routes.intercepted(key));
            assert!(!routes.native(key, true, |_| true));
            assert_eq!(routes.native(key, false, |_| !intercepted), !intercepted);
        }
    }
}
