import CoreLocation
import Foundation

/// Asks macOS where this Mac is, once, when the owner presses the button. macOS shows its own permission
/// question the first time; a refusal is reported in words and nothing is kept.
@MainActor
final class LocationFinder: NSObject, CLLocationManagerDelegate {
    enum Problem: Error {
        case refused, unavailable
        var words: String {
            switch self {
            case .refused: return "Location was refused. Allow it for JARVIS in System Settings, Privacy & Security, Location Services, and try again."
            case .unavailable: return "The Mac could not say where it is."
            }
        }
    }
    private let manager = CLLocationManager()
    private var waiting: CheckedContinuation<(Double, Double), Error>?

    func current() async throws -> (Double, Double) {
        try await withCheckedThrowingContinuation { (c: CheckedContinuation<(Double, Double), Error>) in
            waiting = c
            manager.delegate = self
            manager.desiredAccuracy = kCLLocationAccuracyReduced
            switch manager.authorizationStatus {
            case .denied, .restricted: finish(.failure(Problem.refused))
            case .notDetermined: manager.requestWhenInUseAuthorization()
            default: manager.requestLocation()
            }
        }
    }

    private func finish(_ r: Result<(Double, Double), Error>) {
        guard let c = waiting else { return }
        waiting = nil
        c.resume(with: r)
    }

    nonisolated func locationManagerDidChangeAuthorization(_ m: CLLocationManager) {
        let s = m.authorizationStatus
        Task { @MainActor in
            switch s {
            case .denied, .restricted: self.finish(.failure(Problem.refused))
            case .notDetermined: break
            default: if self.waiting != nil { self.manager.requestLocation() }
            }
        }
    }
    nonisolated func locationManager(_ m: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
        guard let l = locations.last else { return }
        let p = (l.coordinate.latitude, l.coordinate.longitude)
        Task { @MainActor in self.finish(.success(p)) }
    }
    nonisolated func locationManager(_ m: CLLocationManager, didFailWithError error: Error) {
        Task { @MainActor in self.finish(.failure(Problem.unavailable)) }
    }
}
