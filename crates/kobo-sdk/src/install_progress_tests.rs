//! Asking how far an install is, while the install is still owed its answer.

use crate::{ActionId, AppRunner, Context, DeviceRequest, DeviceResult, KoboApp};

#[derive(Default)]
struct Shop(Vec<(DeviceRequest, DeviceResult)>);

impl KoboApp for Shop {
    fn on_start(&mut self, context: &mut Context) {
        context.applications().install("sudoku");
        context.applications().progress();
        context.applications().stop_install();
        context.applications().progress();
    }
    fn on_action(&mut self, _: &mut Context, _: ActionId) {}
    fn on_device_result(&mut self, _: &mut Context, request: DeviceRequest, result: DeviceResult) {
        self.0.push((request, result));
    }
}

#[test]
fn how_far_an_install_is_comes_ahead_of_the_installs_own_answer() {
    let mut runner = AppRunner::new(Shop::default());
    runner.start();
    assert_eq!(runner.outstanding_requests(), 4);
    let half = DeviceResult::AppInstall { done: 1, total: 2 };
    runner.device_result(half.clone());
    runner.device_result(half.clone());
    // Nobody asked for this one, and it takes the place of nothing.
    runner.device_result(half.clone());
    runner.device_result(DeviceResult::Failed(crate::DeviceError::Backend));
    runner.device_result(DeviceResult::Done);
    let sudoku = DeviceRequest::InstallApp {
        id: "sudoku".to_owned(),
    };
    assert_eq!(
        runner.app().0,
        [
            (DeviceRequest::ReadAppInstall, half.clone()),
            (DeviceRequest::ReadAppInstall, half),
            (sudoku, DeviceResult::Failed(crate::DeviceError::Backend)),
            (DeviceRequest::StopAppInstall, DeviceResult::Done),
        ]
    );
    assert_eq!(runner.outstanding_requests(), 0);
}
