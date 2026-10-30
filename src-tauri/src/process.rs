pub fn command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    pinroute_runtime::background_command(program).into()
}
