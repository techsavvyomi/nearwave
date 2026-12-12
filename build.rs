//! Generates Rust types from the Quick Share protocol definitions in `proto/`.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let files = [
        "proto/offline_wire_formats.proto",
        "proto/securegcm.proto",
        "proto/securemessage.proto",
        "proto/ukey.proto",
        "proto/device_to_device_messages.proto",
        "proto/sharing_enums.proto",
        "proto/wire_format.proto",
    ];
    let descriptors = protox::compile(files, ["proto"])?;
    prost_build::Config::new().compile_fds(descriptors)?;
    println!("cargo:rerun-if-changed=proto");
    Ok(())
}
