FROM pytorch/pytorch:2.5.1-cuda12.4-cudnn9-runtime

ENV PYTHONUNBUFFERED=1 \
    HF_HUB_DISABLE_TELEMETRY=1 \
    TOKENIZERS_PARALLELISM=false \
    PARLER_MODEL_DIR=/models/indic-parler-tts \
    PARLER_CACHE_DIR=/cache \
    PARLER_PORT=11500

RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential curl git libsndfile1 \
    && rm -rf /var/lib/apt/lists/*

# Pinned to the official parler-tts commit. The weights come from a public
# mirror of ai4bharat/indic-parler-tts and are SHA-256 checked at startup.
RUN pip install --no-cache-dir \
    "git+https://github.com/huggingface/parler-tts.git@d108732cd57788ec86bc857d99a6cabd66663d68" \
    soundfile

# sentencepiece needs protobuf >= 5.29; parler-tts pulls an older one.
RUN pip install --no-cache-dir --upgrade "protobuf>=5.29"

COPY tts_server.py /app/tts_server.py

WORKDIR /app
EXPOSE 11500
CMD ["python3", "/app/tts_server.py"]
