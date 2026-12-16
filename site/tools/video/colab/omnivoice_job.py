"""Narração OmniVoice numa VM do Colab, rodada em segundo plano por scripts/omnivoice.mjs."""
import hashlib
import importlib
import json
import os
import subprocess
import sys
import tarfile
import urllib.request

WORK = sys.argv[1]
OUT = os.path.join(WORK, 'out')
RATE = 24000
stage = 'preparação'


def status(**data):
    with open(os.path.join(WORK, 'status.tmp'), 'w') as f:
        json.dump(data, f)
    os.replace(os.path.join(WORK, 'status.tmp'), os.path.join(WORK, 'status.json'))


def samples(audio):
    if isinstance(audio, (list, tuple)):
        audio = audio[0]
    if hasattr(audio, 'detach'):
        audio = audio.detach().float().cpu().numpy()
    return audio.squeeze()


def main():
    global stage
    with open(os.path.join(WORK, 'job.json')) as f:
        job = json.load(f)
    try:
        import omnivoice  # noqa: F401
    except ImportError:
        # No Python do próprio Colab: o pacote depende das versões de torch e transformers dele.
        print('instalando omnivoice', flush=True)
        subprocess.run([sys.executable, '-m', 'pip', 'install', '-q', job['package']], check=True)
        importlib.invalidate_caches()
    import soundfile
    import torch
    from omnivoice import OmniVoice

    voice = job['voice']
    with urllib.request.urlopen(voice['url'], timeout=120) as response:
        data = response.read()
    if hashlib.sha256(data).hexdigest() != voice['sha256']:
        raise RuntimeError('a referência baixada não confere com o sha256 esperado')
    reference = os.path.join(WORK, 'reference.wav')
    with open(reference, 'wb') as f:
        f.write(data)

    stage = 'modelo'
    print('carregando o modelo', flush=True)
    model = OmniVoice.from_pretrained('k2-fsa/OmniVoice', device_map='cuda:0', dtype=torch.float16)
    prompt = model.create_voice_clone_prompt(ref_audio=reference, ref_text=voice['text'])

    stage = 'síntese'
    os.makedirs(OUT, exist_ok=True)
    clips = job['clips']
    for index, clip in enumerate(clips):
        # O clone copia a entonação da referência; o instruct puxa o tom para o estilo pedido.
        style = job['styles'][clip['style']]
        extra = {'instruct': style['instruct']} if style.get('instruct') else {}
        audio = samples(model.generate(text=clip['text'], voice_clone_prompt=prompt, **extra))
        # Arquivo pela metade não pode entrar no resultado parcial.
        final = os.path.join(OUT, clip['id'] + '.wav')
        soundfile.write(final + '.tmp', audio, RATE, format='WAV')
        os.replace(final + '.tmp', final)
        print(f'fala {index + 1}/{len(clips)}', flush=True)

    pack()
    status(ok=True)


def pack():
    with tarfile.open(os.path.join(WORK, 'result.tar'), 'w') as tar:
        tar.add(OUT, arcname='out')


os.umask(0o077)
try:
    main()
except BaseException as error:
    # As falas prontas antes da falha voltam para o cache local.
    partial = os.path.isdir(OUT) and bool(os.listdir(OUT))
    if partial:
        pack()
    status(ok=False, partial=partial, stage=stage, error=type(error).__name__)
