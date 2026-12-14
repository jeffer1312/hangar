Pod::Spec.new do |s|
  s.name = 'NativeCrashReport'
  s.version = '0.1.0'
  s.summary = 'Resumo das quedas nativas que o iOS entrega pelo MetricKit.'
  s.description = 'Guarda a última queda nativa (tipo, sinal e endereços) para o app mostrar e contar na abertura seguinte.'
  s.author = 'Hangar'
  s.homepage = 'https://hangar.dev.br'
  # O diagnóstico de queda do MetricKit existe desde o iOS 14; o app aceita 16.4.
  s.platforms = { :ios => '16.4' }
  s.swift_version = '5.9'
  s.source = { git: '' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.frameworks = 'MetricKit'
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES' }
  s.source_files = '**/*.swift'
end
