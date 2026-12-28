use std::env;

pub struct JavaCommand {
    pub jar_path: Option<String>,
    pub main_class: Option<String>,
    pub vm_options: Vec<String>,
    pub app_args: Vec<String>,
}

impl JavaCommand {
    pub fn parse() -> Self {
        let args: Vec<String> = env::args().skip(1).collect();
        let mut jar_path = None;
        let mut main_class = None;
        let mut vm_options = Vec::new();
        let mut app_args = Vec::new();
        let mut found_main = false;
        let mut next_is_jar = false;

        for arg in args {
            if next_is_jar {
                jar_path = Some(arg);
                main_class = None; // jar模式下没有主类名
                found_main = true;
                next_is_jar = false;
                continue;
            }

            if !found_main {
                match arg.as_str() {
                    "-jar" => {
                        next_is_jar = true;
                        vm_options.push(arg);
                    }
                    s if s.ends_with(".jar") => {
                        // 直接传递的jar文件
                        jar_path = Some(arg.clone());
                        main_class = None;
                        found_main = true;
                    }
                    s if !s.starts_with("-") => {
                        // 普通类名
                        main_class = Some(arg.clone());
                        found_main = true;
                    }
                    _ => {
                        vm_options.push(arg);
                    }
                }
            } else {
                app_args.push(arg);
            }
        }

        Self {
            jar_path,
            main_class,
            vm_options,
            app_args,
        }
    }

    pub fn heap_limit(&self) -> Result<usize, String> {
        let Some(size) = self
            .vm_options
            .iter()
            .rev()
            .find_map(|arg| arg.strip_prefix("-Xmx"))
        else {
            return Ok(crate::runtime::heap::DEFAULT_HEAP_SIZE);
        };
        let (number, unit) = match size.as_bytes().last() {
            Some(b'k' | b'K') => (&size[..size.len() - 1], 1024),
            Some(b'm' | b'M') => (&size[..size.len() - 1], 1024 * 1024),
            Some(b'g' | b'G') => (&size[..size.len() - 1], 1024 * 1024 * 1024),
            _ => (size, 1),
        };
        number
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_mul(unit))
            .filter(|bytes| (8..=crate::runtime::heap::MAX_HEAP).contains(bytes))
            .ok_or_else(|| format!("Invalid maximum heap size: -Xmx{size} (8 bytes .. 32 GiB)"))
    }

    pub fn get_entry_point(&self) -> Option<String> {
        if let Some(jar) = &self.jar_path {
            Some(format!("jar:{}", jar))
        } else {
            self.main_class.clone()
        }
    }

    pub fn is_jar_mode(&self) -> bool {
        self.jar_path.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xmx_accepts_bytes_and_binary_units_and_rejects_overflow() {
        let limit = |arg: &str| {
            JavaCommand {
                jar_path: None,
                main_class: None,
                vm_options: vec![arg.into()],
                app_args: vec![],
            }
            .heap_limit()
        };
        assert_eq!(limit("-verbose:gc").unwrap(), 4 * 1024 * 1024);
        assert_eq!(limit("-Xmx1024").unwrap(), 1024);
        assert_eq!(limit("-Xmx64K").unwrap(), 65536);
        assert_eq!(limit("-Xmx1m").unwrap(), 1048576);
        assert_eq!(limit("-Xmx2g").unwrap(), 2 << 30);
        assert_eq!(limit("-Xmx4g").unwrap(), 4 << 30);
        assert_eq!(limit("-Xmx32g").unwrap(), 32 << 30);
        assert!(limit("-Xmx34359738369").is_err());
        for invalid in [
            "-Xmx",
            "-Xmx0",
            "-Xmx-1",
            "-Xmx33g",
            "-Xmx999999999999",
            "-Xmx100kb",
        ] {
            assert!(limit(invalid).is_err());
        }
    }
}
