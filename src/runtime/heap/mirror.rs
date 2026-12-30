use super::*;
impl Heap {
    pub fn get_constant_pool_class(&self, name: &str) -> Option<u32> {
        self.class_mirror(Loader::Bootstrap, name)
            .or_else(|| self.class_mirror(Loader::Application, name))
    }
    pub(crate) fn class_mirror(&self, loader: Loader, name: &str) -> Option<u32> {
        self.class_pool
            .lock()
            .unwrap()
            .get(&loader)?
            .get(name)
            .copied()
    }
    pub fn put_into_class_constant_pool(&self, name: String, id: u32) -> u32 {
        self.publish_mirror(Loader::Bootstrap, name, id)
    }
    pub(crate) fn publish_mirror(&self, loader: Loader, name: String, id: u32) -> u32 {
        self.protect(id);
        if let Loader::User(loader) = loader {
            self.protect(loader);
        }
        let name: Arc<str> = name.into();
        *self
            .class_pool
            .lock()
            .unwrap()
            .entry(loader)
            .or_default()
            .entry(name.clone())
            .or_insert_with(|| {
                self.mirror_names.lock().unwrap().insert(id, (loader, name));
                id
            })
    }
    pub(crate) fn mirror_name(&self, id: u32) -> Option<Arc<str>> {
        self.mirror_names
            .lock()
            .unwrap()
            .get(&id)
            .map(|(_, name)| name.clone())
    }
    pub(crate) fn mirror_loader(&self, id: u32) -> Loader {
        self.mirror_names
            .lock()
            .unwrap()
            .get(&id)
            .map_or(Loader::Bootstrap, |(loader, _)| *loader)
    }
    pub fn get_constant_string_pool(&self, units: &[u16]) -> Option<u32> {
        let pool = self.str_pool.lock().unwrap();
        let read = || pool.get(units).copied();
        match self.concurrent() {
            Some(gc) => gc.marker.weak_read(read),
            None => read(),
        }
    }
    pub fn intern_string(&self, units: Vec<u16>, id: u32) -> u32 {
        let mut pool = self.str_pool.lock().unwrap();
        let current = pool.entry(units).or_insert(id);
        if let Some(gc) = self.concurrent() {
            if gc.marker.weak_read(|| Some(*current)).is_none() {
                *current = id;
            }
        }
        *current
    }
}
