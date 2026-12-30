import ExpoModulesCore
import Foundation
import os

public class AppMemoryModule: Module {
  public func definition() -> ModuleDefinition {
    Name("AppMemory")

    AsyncFunction("read") { () -> [String: Int] in
      var info = task_vm_info_data_t()
      var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<natural_t>.size)
      let result = withUnsafeMutablePointer(to: &info) {
        $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
          task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count)
        }
      }
      guard result == KERN_SUCCESS else {
        throw Exception(name: "AppMemoryUnavailable", description: "task_info \(result)")
      }
      let mb: UInt64 = 1024 * 1024
      return [
        "used": Int(info.phys_footprint / mb),
        "appLeft": Int(UInt64(os_proc_available_memory()) / mb),
        "total": Int(ProcessInfo.processInfo.physicalMemory / mb)
      ]
    }
  }
}
