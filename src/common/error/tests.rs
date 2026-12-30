use super::*;

#[test]
fn test_runtime_exceptions() {
    let npe = Exception::null_pointer("Cannot invoke method on null");
    assert!(npe.is_runtime_exception());
    assert!(!npe.is_checked_exception());
    assert_eq!(npe.type_name(), "NullPointerException");

    let aob = Exception::array_index_out_of_bounds(5, 3, "Index out of bounds");
    assert!(aob.is_runtime_exception());
    assert_eq!(aob.message(), "Index out of bounds (index=5, length=3)");

    let cast = Exception::class_cast("String", "Integer", "Cannot cast");
    assert!(cast.is_runtime_exception());
    assert_eq!(cast.message(), "Cannot cast (from=String, to=Integer)");
}

#[test]
fn test_checked_exceptions() {
    let io_err = Exception::io_error(
        IOErrorKind::NotFound,
        "File not found",
        Some("/tmp/test.txt".to_string()),
    );
    assert!(!io_err.is_runtime_exception());
    assert!(io_err.is_checked_exception());
    assert_eq!(
        io_err.message(),
        "File not found: File not found at '/tmp/test.txt'"
    );

    let cnf = Exception::class_not_found("com.example.Test", "Class missing");
    assert!(!cnf.is_runtime_exception());
    assert!(cnf.is_checked_exception());
}

#[test]
fn test_class_format_offset() {
    assert_eq!(
        JvmError::class_format("Test", "Invalid tag", Some(42)).message(),
        "Invalid tag (class=Test, offset=42)"
    );
    assert_eq!(
        JvmError::class_format("Test", "Invalid tag", None).message(),
        "Invalid tag (class=Test)"
    );
}

#[test]
fn test_errors() {
    let oom = JvmError::out_of_memory(1024 * 1024 * 1024, 512 * 1024 * 1024, "Java heap space");
    assert!(oom.is_virtual_machine_error());
    assert!(!oom.is_linkage_error());
    assert_eq!(
        oom.message(),
        "Java heap space (heap=1073741824, requested=536870912)"
    );

    let format_err = JvmError::class_format("com.example.Test", "Invalid magic number", Some(0));
    assert!(!format_err.is_virtual_machine_error());
    assert!(format_err.is_linkage_error());
    assert_eq!(
        format_err.message(),
        "Invalid magic number (class=com.example.Test, offset=0)"
    );

    let method_err = JvmError::no_such_method("com.example.Test", "run", "Method not found");
    assert!(method_err.is_linkage_error());
}

#[test]
fn test_throwable_conversions() {
    let exception: Throwable = Exception::null_pointer("test").into();
    assert!(!exception.is_error());
    assert!(exception.is_runtime_exception());

    let error: Throwable = JvmError::class_format("Test", "error", None).into();
    assert!(error.is_error());
    assert!(error.is_linkage_error());
}
