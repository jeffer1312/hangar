import ExpoModulesCore
import Foundation
import MetricKit

public class NativeCrashReportModule: Module {
  public func definition() -> ModuleDefinition {
    // Num reload do JS o módulo novo nasce antes de o velho sair: o velho só tira o ouvinte se ainda for o dele.
    let owner = ObjectIdentifier(self)
    Name("NativeCrashReport")
    Events("crash")

    // O iOS entrega a queda na abertura seguinte, às vezes antes do JS ouvir: o coletor guarda e só avisa.
    OnCreate {
      NativeCrashCollector.shared.setListener(owner) { [weak self] in self?.sendEvent("crash", [:]) }
      NativeCrashCollector.shared.start()
    }

    OnDestroy {
      NativeCrashCollector.shared.clearListener(owner)
    }

    // Ler não apaga: só depois de o JS gravar ele confirma, e uma falha de gravação não perde a queda.
    Function("pending") { () -> String? in
      NativeCrashCollector.shared.pending()
    }

    Function("consume") { (json: String) in
      NativeCrashCollector.shared.consume(json)
    }
  }
}

final class NativeCrashCollector: NSObject, MXMetricManagerSubscriber {
  static let shared = NativeCrashCollector()

  private static let pendingKey = "hangar.nativeCrash.pending"
  private static let lastSeenKey = "hangar.nativeCrash.lastSeenAt"
  private static let maxFrames = 40
  private static let identifierChars = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_.")
  private static let binaryChars = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789_.+-")

  private let lock = NSLock()
  private var started = false
  private var listener: (owner: ObjectIdentifier, notify: () -> Void)?

  func setListener(_ owner: ObjectIdentifier, _ notify: @escaping () -> Void) {
    lock.lock(); listener = (owner, notify); lock.unlock()
  }

  func clearListener(_ owner: ObjectIdentifier) {
    lock.lock()
    if listener?.owner == owner { listener = nil }
    lock.unlock()
  }

  func start() {
    lock.lock()
    let first = !started
    started = true
    lock.unlock()
    guard first else { return }
    MXMetricManager.shared.add(self)
    // O que chegou antes do assinante desta vida (a queda da vida anterior).
    handle(MXMetricManager.shared.pastDiagnosticPayloads)
  }

  func didReceive(_ payloads: [MXDiagnosticPayload]) {
    handle(payloads)
  }

  func pending() -> String? {
    lock.lock()
    defer { lock.unlock() }
    return UserDefaults.standard.string(forKey: Self.pendingKey)
  }

  /// Apaga só a queda que o JS gravou: uma mais nova que chegou no meio continua guardada.
  func consume(_ json: String) {
    lock.lock()
    defer { lock.unlock() }
    let defaults = UserDefaults.standard
    if defaults.string(forKey: Self.pendingKey) == json { defaults.removeObject(forKey: Self.pendingKey) }
  }

  private func handle(_ payloads: [MXDiagnosticPayload]) {
    lock.lock()
    let defaults = UserDefaults.standard
    // O passado do MetricKit se repete a cada abertura: só passa o que é mais novo que o último guardado.
    let lastSeen = defaults.double(forKey: Self.lastSeenKey)
    var newest: (at: Date, crash: MXCrashDiagnostic)?
    for payload in payloads {
      let at = payload.timeStampEnd
      guard at.timeIntervalSince1970 > lastSeen else { continue }
      let crashes: [MXCrashDiagnostic]? = payload.crashDiagnostics
      for crash in crashes ?? [] where newest == nil || at >= newest!.at {
        newest = (at, crash)
      }
    }
    var stored = false
    if let newest,
       let data = try? JSONSerialization.data(withJSONObject: summary(newest.crash, at: newest.at)),
       let json = String(data: data, encoding: .utf8) {
      defaults.set(json, forKey: Self.pendingKey)
      defaults.set(newest.at.timeIntervalSince1970, forKey: Self.lastSeenKey)
      stored = true
    }
    let notify = listener?.notify
    lock.unlock()
    if stored { notify?() }
  }

  /// Só números, nomes de classe e de biblioteca: a mensagem da exceção (`composedMessage`) pode ter texto da conversa.
  private func summary(_ crash: MXCrashDiagnostic, at: Date) -> [String: Any] {
    let formatter = ISO8601DateFormatter()
    formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
    var out: [String: Any] = ["timestamp": formatter.string(from: at), "frames": frames(crash)]
    let version: String? = crash.applicationVersion
    let meta: MXMetaData? = crash.metaData
    let build: String? = meta?.applicationBuildVersion
    let type: NSNumber? = crash.exceptionType
    let code: NSNumber? = crash.exceptionCode
    let signal: NSNumber? = crash.signal
    let reason: String? = crash.terminationReason
    if let value = token(version, Self.binaryChars) { out["appVersion"] = value }
    if let value = token(build, Self.binaryChars) { out["appBuild"] = value }
    // A queda pode ser de um binário anterior ao instalado agora: o JS só atribui o runtime atual quando é o mesmo.
    let info = Bundle.main.infoDictionary
    out["sameBinary"] = version != nil && build != nil
      && version == info?["CFBundleShortVersionString"] as? String && build == info?["CFBundleVersion"] as? String
    if let type { out["exceptionType"] = type.intValue }
    if let code { out["exceptionCode"] = code.int64Value }
    if let signal { out["signal"] = signal.intValue }
    if let reason, !reason.isEmpty { out["terminationReason"] = String(reason.prefix(300)) }
    if #available(iOS 17.0, *) {
      let exception: MXCrashDiagnosticObjectiveCExceptionReason? = crash.exceptionReason
      let className: String? = exception?.className
      let exceptionName: String? = exception?.exceptionName
      if let value = token(className, Self.identifierChars) { out["exceptionClass"] = value }
      // O nome do RCTFatal leva a mensagem do JS depois de `:`; fica só o identificador do começo.
      if let value = token(exceptionName, Self.identifierChars) { out["exceptionName"] = value }
    }
    return out
  }

  /// A thread que caiu, do topo para baixo, como `biblioteca+0xdeslocamento`.
  private func frames(_ crash: MXCrashDiagnostic) -> [String] {
    let tree: MXCallStackTree? = crash.callStackTree
    guard let data = tree?.jsonRepresentation(),
          let root = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
          // A árvore vem embrulhada em `callStackTree` no formato documentado; sem o embrulho, lê da raiz.
          let stacks = ((root["callStackTree"] as? [String: Any]) ?? root)["callStacks"] as? [[String: Any]] else { return [] }
    let crashed = stacks.first { ($0["threadAttributed"] as? Bool) == true } ?? stacks.first
    var level = crashed?["callStackRootFrames"] as? [[String: Any]] ?? []
    var out: [String] = []
    while let frame = level.first, out.count < Self.maxFrames {
      let binary = token(frame["binaryName"] as? String, Self.binaryChars) ?? "?"
      let offset = (frame["offsetIntoBinaryTextSegment"] as? NSNumber)?.uint64Value ?? 0
      out.append("\(binary)+0x\(String(offset, radix: 16))")
      level = frame["subFrames"] as? [[String: Any]] ?? []
    }
    return out
  }

  /// O começo do texto enquanto só tem os caracteres permitidos, até 80.
  private func token(_ value: String?, _ allowed: CharacterSet) -> String? {
    guard let value else { return nil }
    var out = String.UnicodeScalarView()
    for scalar in value.unicodeScalars {
      guard allowed.contains(scalar), out.count < 80 else { break }
      out.append(scalar)
    }
    return out.isEmpty ? nil : String(out)
  }
}
