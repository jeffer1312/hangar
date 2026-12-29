Pod::Spec.new do |s|
  s.name = 'AppMemory'
  s.version = '0.1.0'
  s.summary = 'Memória usada pelo app.'
  s.description = 'Lê quanta memória o sistema cobra do app e quanto ainda resta.'
  s.author = 'Hangar'
  s.homepage = 'https://hangar.dev.br'
  s.platforms = { :ios => '16.4' }
  s.swift_version = '5.9'
  s.source = { git: '' }
  s.static_framework = true
  s.dependency 'ExpoModulesCore'
  s.pod_target_xcconfig = { 'DEFINES_MODULE' => 'YES' }
  s.source_files = '**/*.swift'
end
