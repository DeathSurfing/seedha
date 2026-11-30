FROM pytorch/pytorch:2.7.1-cuda12.6-cudnn9-runtime

ENV PYTHONUNBUFFERED=1 \
    HF_HUB_DISABLE_TELEMETRY=1 \
    TOKENIZERS_PARALLELISM=false \
    TADA_MODEL_DIR=/models/tada-1b \
    TADA_REFS_DIR=/refs \
    TADA_CACHE_DIR=/cache \
    TADA_TOKENIZER=/models/llama-tokenizer \
    TADA_PORT=11500

RUN apt-get update && apt-get install -y --no-install-recommends \
    curl git libsndfile1 \
    && rm -rf /var/lib/apt/lists/*

RUN pip install --no-cache-dir hume-tada==0.1.9

COPY tts_server.py /app/tts_server.py

WORKDIR /app
EXPOSE 11500
CMD ["python3", "/app/tts_server.py"]
