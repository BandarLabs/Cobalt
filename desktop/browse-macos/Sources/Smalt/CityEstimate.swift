import AppKit
import CoreLocation

/// A single native request for an open location sheet. The engine sees only
/// the final text the user elects to share.
final class CityEstimate: NSObject, CLLocationManagerDelegate {
    private let manager = CLLocationManager()
    private var receive: ((String?) -> Void)?
    private var deadline: Timer?

    func start(_ receive: @escaping (String?) -> Void) {
        self.receive = receive
        manager.desiredAccuracy = kCLLocationAccuracyKilometer
        manager.delegate = self
        deadline = Timer.scheduledTimer(withTimeInterval: 20, repeats: false) {
            [weak self] _ in self?.finish(nil)
        }
        manager.requestLocation()
    }

    func cancel() {
        receive = nil
        deadline?.invalidate()
        deadline = nil
        manager.delegate = nil
        manager.stopUpdatingLocation()
    }

    private func finish(_ text: String?) {
        let callback = receive
        cancel()
        callback?(text)
    }

    func locationManager(_ manager: CLLocationManager, didFailWithError error: Error) {
        finish(nil)
    }

    func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
        guard let fix = locations.last, CLLocationCoordinate2DIsValid(fix.coordinate),
              abs(fix.timestamp.timeIntervalSinceNow) <= 300,
              fix.horizontalAccuracy.isFinite, fix.horizontalAccuracy > 0 else { return finish(nil) }
        let radius = max(25000, ceil(fix.horizontalAccuracy) + 8000)
        finish(String(format: "%.1f, %.1f, %.0f", locale: Locale(identifier: "en_US_POSIX"),
                      fix.coordinate.latitude, fix.coordinate.longitude, radius))
    }
}
