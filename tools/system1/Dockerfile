FROM python:3.11-slim

RUN apt-get update && apt-get install -y --no-install-recommends \
    libsndfile1 libgomp1 curl \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY requirements-docker.txt ./
RUN pip install --no-cache-dir --upgrade pip \
    && pip install --no-cache-dir torch==2.15.0 --index-url https://download.pytorch.org/whl/cpu \
    && pip install --no-cache-dir -r requirements-docker.txt

COPY classifier.py server.py ./

# Warm the Silero and YAMNet caches so the container can start offline.
RUN python -c "from classifier import SileroVad, YamnetMusic; SileroVad(); YamnetMusic()"

EXPOSE 11502
CMD ["python", "server.py", "--host", "0.0.0.0", "--port", "11502"]
