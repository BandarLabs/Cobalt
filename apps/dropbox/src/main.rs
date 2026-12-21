use std::process::ExitCode;

fn main() -> ExitCode {
    let inbox = kobo_cloud_ui::inbox("dropbox", "Dropbox", "the Cobalt app folder in Dropbox");
    kobo_sdk::run("dropbox", inbox).map_or(ExitCode::FAILURE, |()| ExitCode::SUCCESS)
}
