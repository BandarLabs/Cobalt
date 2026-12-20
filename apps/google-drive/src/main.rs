use std::process::ExitCode;

fn main() -> ExitCode {
    let inbox = kobo_cloud_ui::inbox(
        "google-drive",
        "Google Drive",
        "the Cobalt folder in My Drive",
    );
    kobo_sdk::run("google-drive", inbox).map_or(ExitCode::FAILURE, |()| ExitCode::SUCCESS)
}
