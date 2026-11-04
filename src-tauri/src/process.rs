pub fn command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    vela_runtime::background_command(program).into()
}
