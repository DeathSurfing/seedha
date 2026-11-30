FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl wget python3 libgomp1 espeak-ng \
    && rm -rf /var/lib/apt/lists/*

RUN wget -qO- https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_linux_x86_64.tar.gz \
    | tar -xz -C /opt

RUN mkdir -p /voices \
    && wget -q -O /voices/lessac.onnx \
        https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/lessac/medium/en_US-lessac-medium.onnx \
    && wget -q -O /voices/lessac.onnx.json \
        https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/lessac/medium/en_US-lessac-medium.onnx.json \
    && wget -q -O /voices/kathleen.onnx \
        https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/kathleen/low/en_US-kathleen-low.onnx \
    && wget -q -O /voices/kathleen.onnx.json \
        https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/kathleen/low/en_US-kathleen-low.onnx.json \
    && wget -q -O /voices/alan.onnx \
        https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_GB/alan/low/en_GB-alan-low.onnx \
    && wget -q -O /voices/alan.onnx.json \
        https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_GB/alan/low/en_GB-alan-low.onnx.json \
    && wget -q -O /voices/ryan.onnx \
        https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/ryan/medium/en_US-ryan-medium.onnx \
    && wget -q -O /voices/ryan.onnx.json \
        https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/ryan/medium/en_US-ryan-medium.onnx.json

COPY piper_tts_server.py /app/

ENV LD_LIBRARY_PATH=/opt/piper
ENV ESPEAK_DATA_PATH=/opt/piper
ENV PIPER_EXE=/opt/piper/piper
WORKDIR /opt/piper
EXPOSE 11500
CMD ["python3", "/app/piper_tts_server.py"]
