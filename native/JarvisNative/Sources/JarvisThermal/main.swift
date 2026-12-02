// Prints the operating system's thermal state, one word, and exits: nominal, fair, serious or critical.
// Apple exposes the precise state only through ProcessInfo.thermalState; the Rust host uses this helper
// when it is installed and otherwise falls back to an approximation from `pmset`.
import Foundation

switch ProcessInfo.processInfo.thermalState {
case .nominal: print("nominal")
case .fair: print("fair")
case .serious: print("serious")
case .critical: print("critical")
@unknown default: print("unknown")
}
