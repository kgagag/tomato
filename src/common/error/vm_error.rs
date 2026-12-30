use super::IOErrorKind;

/// 虚拟机错误类型
///
/// 对应 Java 的 Error 类及其子类，表示严重问题：
/// - 应用程序不应捕获这些错误
/// - 通常表示系统资源耗尽或 JVM 内部错误
#[derive(Debug, Clone, PartialEq)]
pub enum JvmError {
    // ========== VirtualMachineError（虚拟机错误）==========
    // 这些错误继承自 java.lang.VirtualMachineError
    /// 内存溢出错误
    /// 当 JVM 无法分配对象所需内存，且垃圾收集器无法提供更多内存时抛出
    OutOfMemoryError {
        heap_size: u64,
        requested: u64,
        message: String,
    },

    /// 栈溢出错误
    /// 当应用程序递归太深而发生栈溢出时抛出
    StackOverflowError {
        thread_name: String,
        stack_depth: usize,
        message: String,
    },

    /// 内部错误
    /// 发生 JVM 内部错误或资源限制时抛出
    InternalError {
        message: String,
        line_number: u32,
        file_name: String,
    },

    /// 未知错误
    /// 发生未知但严重的异常时抛出
    UnknownError(String),

    // ========== LinkageError（链接错误）==========
    // 这些错误继承自 java.lang.LinkageError
    /// 类定义未找到错误
    /// 当 JVM 或 ClassLoader 实例试图加载类定义但未找到时抛出
    LinkageError(String),
    ClassCircularityError(String),
    NoClassDefFoundError {
        class_name: String,
        cause: Option<String>,
        message: String,
    },

    /// 类格式错误
    /// 当 JVM 试图读取类文件并确定文件格式不正确时抛出
    ClassFormatError {
        class_name: String,
        offset: Option<u32>,
        message: String,
    },

    /// 不支持的类版本错误
    /// 当 JVM 试图读取类文件，但发现文件的主次版本号不受支持时抛出
    UnsupportedClassVersionError {
        class_name: String,
        version: String,
        supported_versions: Option<String>,
        message: String,
    },

    /// 字段未找到错误
    /// 当应用程序试图访问类的指定字段，但该类不再包含该字段时抛出
    NoSuchFieldError {
        class_name: String,
        field_name: String,
        field_descriptor: Option<String>,
        message: String,
    },

    /// 方法未找到错误
    /// 当应用程序试图调用类的指定方法，但该类不再包含该方法时抛出
    NoSuchMethodError {
        class_name: String,
        method_name: String,
        method_descriptor: Option<String>,
        message: String,
    },

    /// 抽象方法错误
    /// 当应用程序试图调用抽象方法时抛出
    AbstractMethodError {
        class_name: String,
        method_name: String,
        message: String,
    },

    /// 非法访问错误
    /// 当应用程序试图访问或修改它无法访问的字段，或调用它无法访问的方法时抛出
    IllegalAccessError {
        class_name: String,
        member_name: String,
        member_type: String,
        message: String,
    },

    /// 实例化错误
    /// 当应用程序试图使用 Class 的 newInstance 方法实例化一个抽象类或接口时抛出
    InstantiationError {
        class_name: String,
        reason: String,
        message: String,
    },

    /// 不兼容的类更改错误
    /// 当某个类的定义发生不兼容更改时抛出
    IncompatibleClassChangeError {
        class_name: String,
        change_type: ClassChangeType,
        message: String,
    },

    /// 不满足链接错误
    /// 当链接器无法解析符号引用时抛出，通常涉及本地方法
    UnsatisfiedLinkError {
        library_name: String,
        function_name: Option<String>,
        os_error: Option<String>,
        message: String,
    },

    /// 验证错误
    /// 当类文件验证失败时抛出
    VerifyError {
        class_name: String,
        bytecode_offset: u32,
        verification_error: String,
        message: String,
    },

    /// 引导方法错误
    /// 当 invokedynamic 指令的引导方法出错时抛出
    BootstrapMethodError {
        method_name: String,
        cause: Option<String>,
        message: String,
    },

    // ========== Thread Error（线程错误）==========
    /// 线程死亡错误
    /// 当调用 Thread.stop 方法时抛出（已弃用）
    ThreadDeath(String),

    // ========== Assertion Error（断言错误）==========
    /// 断言错误
    /// 当断言语句失败时抛出
    AssertionError {
        condition: String,
        file: Option<String>,
        line: Option<u32>,
        message: String,
    },

    // ========== Other Critical Errors（其他严重错误）==========
    /// IO 错误
    /// 发生严重 I/O 错误时抛出
    IOError {
        kind: IOErrorKind,
        message: String,
        path: Option<String>,
    },

    /// 异常初始化器错误
    /// 当静态初始化器中发生意外异常时抛出
    ExceptionInInitializerError {
        class_name: String,
        cause: String,
        message: String,
    },
}

/// 类不兼容更改类型
#[derive(Debug, Clone, PartialEq)]
pub enum ClassChangeType {
    /// 添加/删除方法
    MethodChanged,
    /// 添加/删除字段
    FieldChanged,
    /// 更改类层次结构（如父类变更）
    HierarchyChanged,
    /// 更改访问权限
    AccessChanged,
    /// 更改方法签名
    SignatureChanged,
    /// 更改类/接口状态
    ClassToInterface,
    InterfaceToClass,
    /// 添加/删除接口实现
    InterfaceChanged,
    /// 静态成员变为实例成员，或反之
    StaticNonStaticChanged,
}

impl JvmError {
    /// 获取错误信息
    pub fn message(&self) -> String {
        match self {
            JvmError::OutOfMemoryError {
                heap_size,
                requested,
                message,
            } => {
                format!("{} (heap={}, requested={})", message, heap_size, requested)
            }

            JvmError::StackOverflowError {
                thread_name,
                stack_depth,
                message,
            } => {
                format!(
                    "{} (thread={}, depth={})",
                    message, thread_name, stack_depth
                )
            }

            JvmError::InternalError {
                message,
                line_number,
                file_name,
            } => {
                format!("{} (at {}:{})", message, file_name, line_number)
            }

            JvmError::LinkageError(msg)
            | JvmError::ClassCircularityError(msg)
            | JvmError::UnknownError(msg)
            | JvmError::ThreadDeath(msg) => msg.clone(),

            JvmError::NoClassDefFoundError {
                class_name,
                cause,
                message,
            } => {
                if let Some(c) = cause {
                    format!("{} (class={}, cause={})", message, class_name, c)
                } else {
                    format!("{} (class={})", message, class_name)
                }
            }

            JvmError::ClassFormatError {
                class_name,
                offset,
                message,
            } => match offset {
                Some(offset) => format!("{} (class={}, offset={})", message, class_name, offset),
                None => format!("{} (class={})", message, class_name),
            },

            JvmError::UnsupportedClassVersionError {
                class_name,
                version,
                supported_versions,
                message,
            } => {
                if let Some(supported) = supported_versions {
                    format!(
                        "{} (class={}, version={}, supported={})",
                        message, class_name, version, supported
                    )
                } else {
                    format!("{} (class={}, version={})", message, class_name, version)
                }
            }

            JvmError::NoSuchFieldError {
                class_name,
                field_name,
                field_descriptor,
                message,
            } => {
                if let Some(desc) = field_descriptor {
                    format!(
                        "{} (class={}, field={}, descriptor={})",
                        message, class_name, field_name, desc
                    )
                } else {
                    format!("{} (class={}, field={})", message, class_name, field_name)
                }
            }

            JvmError::NoSuchMethodError {
                class_name,
                method_name,
                method_descriptor,
                message,
            } => {
                if let Some(desc) = method_descriptor {
                    format!(
                        "{} (class={}, method={}, descriptor={})",
                        message, class_name, method_name, desc
                    )
                } else {
                    format!("{} (class={}, method={})", message, class_name, method_name)
                }
            }

            JvmError::AbstractMethodError {
                class_name,
                method_name,
                message,
            } => {
                format!("{} (class={}, method={})", message, class_name, method_name)
            }

            JvmError::IllegalAccessError {
                class_name,
                member_name,
                member_type,
                message,
            } => {
                if member_name.is_empty() {
                    format!("{message} (class={class_name})")
                } else {
                    format!("{message} (class={class_name}, {member_type}={member_name})")
                }
            }

            JvmError::InstantiationError {
                class_name,
                reason,
                message,
            } => {
                format!("{} (class={}, reason={})", message, class_name, reason)
            }

            JvmError::IncompatibleClassChangeError {
                class_name,
                change_type,
                message,
            } => {
                format!(
                    "{} (class={}, change={:?})",
                    message, class_name, change_type
                )
            }

            JvmError::UnsatisfiedLinkError {
                library_name,
                function_name,
                os_error,
                message,
            } => {
                let mut details = vec![format!("library={}", library_name)];
                if let Some(func) = function_name {
                    details.push(format!("function={}", func));
                }
                if let Some(error) = os_error {
                    details.push(format!("os_error={}", error));
                }
                format!("{} ({})", message, details.join(", "))
            }

            JvmError::VerifyError {
                class_name,
                bytecode_offset,
                verification_error,
                message,
            } => {
                format!(
                    "{} (class={}, offset={}, error={})",
                    message, class_name, bytecode_offset, verification_error
                )
            }

            JvmError::BootstrapMethodError {
                method_name,
                cause,
                message,
            } => {
                if let Some(c) = cause {
                    format!("{} (method={}, cause={})", message, method_name, c)
                } else {
                    format!("{} (method={})", message, method_name)
                }
            }

            JvmError::AssertionError {
                condition,
                file,
                line,
                message,
            } => {
                let location = match (file, line) {
                    (Some(f), Some(l)) => format!(" at {}:{}", f, l),
                    (Some(f), None) => format!(" at {}", f),
                    (None, Some(l)) => format!(" at line {}", l),
                    (None, None) => String::new(),
                };
                format!("{} (condition={}){}", message, condition, location)
            }

            JvmError::IOError {
                kind,
                message,
                path,
            } => {
                if let Some(p) = path {
                    format!("{}: {} at '{}'", kind, message, p)
                } else {
                    format!("{}: {}", kind, message)
                }
            }

            JvmError::ExceptionInInitializerError {
                class_name,
                cause,
                message,
            } => {
                format!("{} (class={}, cause={})", message, class_name, cause)
            }
        }
    }

    /// 获取错误类型名称
    pub fn type_name(&self) -> &'static str {
        match self {
            JvmError::OutOfMemoryError { .. } => "OutOfMemoryError",
            JvmError::StackOverflowError { .. } => "StackOverflowError",
            JvmError::InternalError { .. } => "InternalError",
            JvmError::LinkageError(_) => "LinkageError",
            JvmError::ClassCircularityError(_) => "ClassCircularityError",
            JvmError::UnknownError(_) => "UnknownError",
            JvmError::NoClassDefFoundError { .. } => "NoClassDefFoundError",
            JvmError::ClassFormatError { .. } => "ClassFormatError",
            JvmError::UnsupportedClassVersionError { .. } => "UnsupportedClassVersionError",
            JvmError::NoSuchFieldError { .. } => "NoSuchFieldError",
            JvmError::NoSuchMethodError { .. } => "NoSuchMethodError",
            JvmError::AbstractMethodError { .. } => "AbstractMethodError",
            JvmError::IllegalAccessError { .. } => "IllegalAccessError",
            JvmError::InstantiationError { .. } => "InstantiationError",
            JvmError::IncompatibleClassChangeError { .. } => "IncompatibleClassChangeError",
            JvmError::UnsatisfiedLinkError { .. } => "UnsatisfiedLinkError",
            JvmError::VerifyError { .. } => "VerifyError",
            JvmError::BootstrapMethodError { .. } => "BootstrapMethodError",
            JvmError::ThreadDeath(_) => "ThreadDeath",
            JvmError::AssertionError { .. } => "AssertionError",
            JvmError::IOError { .. } => "IOError",
            JvmError::ExceptionInInitializerError { .. } => "ExceptionInInitializerError",
        }
    }

    /// 判断是否为链接错误
    pub fn is_linkage_error(&self) -> bool {
        matches!(
            self,
            JvmError::LinkageError(_)
                | JvmError::ClassCircularityError(_)
                | JvmError::NoClassDefFoundError { .. }
                | JvmError::ClassFormatError { .. }
                | JvmError::UnsupportedClassVersionError { .. }
                | JvmError::NoSuchFieldError { .. }
                | JvmError::NoSuchMethodError { .. }
                | JvmError::AbstractMethodError { .. }
                | JvmError::IllegalAccessError { .. }
                | JvmError::InstantiationError { .. }
                | JvmError::IncompatibleClassChangeError { .. }
                | JvmError::UnsatisfiedLinkError { .. }
                | JvmError::VerifyError { .. }
                | JvmError::BootstrapMethodError { .. }
        )
    }

    /// 判断是否为虚拟机错误
    pub fn is_virtual_machine_error(&self) -> bool {
        matches!(
            self,
            JvmError::OutOfMemoryError { .. }
                | JvmError::StackOverflowError { .. }
                | JvmError::InternalError { .. }
                | JvmError::UnknownError(_)
        )
    }
}

impl JvmError {
    /// 创建内存溢出错误
    pub fn out_of_memory(heap_size: u64, requested: u64, msg: impl Into<String>) -> Self {
        JvmError::OutOfMemoryError {
            heap_size,
            requested,
            message: msg.into(),
        }
    }

    /// 创建栈溢出错误
    pub fn stack_overflow(
        thread_name: impl Into<String>,
        stack_depth: usize,
        msg: impl Into<String>,
    ) -> Self {
        JvmError::StackOverflowError {
            thread_name: thread_name.into(),
            stack_depth,
            message: msg.into(),
        }
    }

    /// 创建类格式错误
    pub fn class_format(
        class_name: impl Into<String>,
        msg: impl Into<String>,
        offset: Option<u32>,
    ) -> Self {
        JvmError::ClassFormatError {
            class_name: class_name.into(),
            offset,
            message: msg.into(),
        }
    }

    /// 创建类未找到定义错误
    pub fn no_class_def_found(
        class_name: impl Into<String>,
        msg: impl Into<String>,
        cause: Option<String>,
    ) -> Self {
        JvmError::NoClassDefFoundError {
            class_name: class_name.into(),
            cause,
            message: msg.into(),
        }
    }

    /// 创建方法未找到错误
    pub fn no_such_method(
        class_name: impl Into<String>,
        method_name: impl Into<String>,
        msg: impl Into<String>,
    ) -> Self {
        JvmError::NoSuchMethodError {
            class_name: class_name.into(),
            method_name: method_name.into(),
            method_descriptor: None,
            message: msg.into(),
        }
    }

    /// 创建字段未找到错误
    pub fn no_such_field(
        class_name: impl Into<String>,
        field_name: impl Into<String>,
        msg: impl Into<String>,
    ) -> Self {
        JvmError::NoSuchFieldError {
            class_name: class_name.into(),
            field_name: field_name.into(),
            field_descriptor: None,
            message: msg.into(),
        }
    }
}
