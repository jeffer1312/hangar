"""Voz pessoal do Hangar. Roda apenas na VM temporária do Colab."""
import hashlib
import importlib
import json
import os
from pathlib import Path
import random
import subprocess
import sys
import tarfile

WORK = Path(sys.argv[1])
OUT = WORK / 'out'
REFERENCE = WORK / 'reference.wav'
stage = 'preparação'


def finish(**status):
    ready = list(OUT.glob('*.wav'))
    if ready:
        with tarfile.open(WORK / 'result.tar', 'w') as tar:
            for path in ready:
                tar.add(path, arcname='out/' + path.name)
    temp = WORK / 'status.tmp'
    temp.write_text(json.dumps({**status, 'partial': bool(ready) and not status['ok']}))
    temp.replace(WORK / 'status.json')


def main():
    global stage
    job = json.loads((WORK / 'job.json').read_text())
    if hashlib.sha256(REFERENCE.read_bytes()).hexdigest() != job['sha256']:
        raise ValueError('A referência da Lia chegou incompleta')
    print('Preparando o VoxCPM2', flush=True)
    pip = [sys.executable, '-m', 'pip', 'install', '-q']
    subprocess.run([*pip, '--no-deps', 'voxcpm==2.0.3'], check=True)
    subprocess.run([*pip, 'transformers==4.57.3', 'soundfile', 'librosa>=0.11', 'einops',
                    'sentencepiece', 'safetensors', 'protobuf'], check=True)
    importlib.invalidate_caches()
    import numpy as np
    import soundfile as sf
    import torch
    from huggingface_hub import snapshot_download
    from voxcpm import VoxCPM

    stage = 'modelo'
    path = snapshot_download('openbmb/VoxCPM2', revision=job['revision'],
                             ignore_patterns=['*.md', '*.gif', '*.mp4', '*.wav', '*.png', '*.jpg'])
    model = VoxCPM.from_pretrained(path, load_denoiser=False, optimize=False, device='cuda')
    stage = 'síntese'
    OUT.mkdir(exist_ok=True)
    for index, clip in enumerate(job['clips'], 1):
        # A mesma fala deve soar igual quando só parte do roteiro sai do cache.
        seed = int(clip['id'][:8], 16)
        torch.manual_seed(seed)
        np.random.seed(seed)
        random.seed(seed)
        with torch.inference_mode():
            audio = model.generate(
                text=clip['text'], reference_wav_path=str(REFERENCE), prompt_wav_path=str(REFERENCE),
                prompt_text=job['prompt'], normalize=False, denoise=False, cfg_value=job['cfg'],
                inference_timesteps=job['steps'], max_len=job['maxLength'],
            )
        final = OUT / (clip['id'] + '.wav')
        temp = final.with_suffix('.tmp')
        sf.write(temp, audio, model.tts_model.sample_rate, format='WAV')
        temp.replace(final)
        print(f"fala {index}/{len(job['clips'])}", flush=True)


os.umask(0o077)
os.environ.update(HF_HUB_DISABLE_TELEMETRY='1', HF_HUB_DISABLE_XET='1', TOKENIZERS_PARALLELISM='false')
try:
    main()
except BaseException as error:
    finish(ok=False, stage=stage, error=type(error).__name__)
else:
    finish(ok=True)
finally:
    REFERENCE.unlink(missing_ok=True)
    (WORK / 'job.json').unlink(missing_ok=True)
