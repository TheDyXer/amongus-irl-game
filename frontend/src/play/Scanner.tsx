import { useEffect, useEffectEvent, useId, useRef, useState } from 'react';
import { useServer } from '../api/state';
import { Button, Layer } from '../components';
import { useT } from '../i18n';
import { bold, shouldSend, tokenFromQr, type Found } from './scan';
import './scan.css';

type Decode = typeof import('./decode').decodeFrame;

/** The pause between two looks: at most 10 a second. */
const LOOK_MS = 100;
/** Frames are scaled down to this short side; enough for a badge at arm's length, and quick to decode. */
const SHORT_SIDE = 480;

/** The found code in the picture that the camera shows now. The frame stays in this canvas only. */
function look(video: HTMLVideoElement, paint: CanvasRenderingContext2D, decode: Decode): Found | null {
  if (!video.videoWidth) return null; // no picture yet
  const scale = Math.min(1, SHORT_SIDE / Math.min(video.videoWidth, video.videoHeight));
  const width = Math.round(video.videoWidth * scale);
  const height = Math.round(video.videoHeight * scale);
  paint.canvas.width = width;
  paint.canvas.height = height;
  paint.drawImage(video, 0, 0, width, height);
  const text = decode(paint.getImageData(0, 0, width, height).data, width, height);
  return text === null ? null : tokenFromQr(text);
}

/** The camera with a QR reader; without a usable camera, the hint to use the phone's camera app; without the reader, RELOAD. */
export default function Scanner({ onToken, onClose }: { onToken: (found: Found) => void; onClose: () => void }) {
  const t = useT();
  const id = useId();
  const { connected } = useServer();
  const video = useRef<HTMLVideoElement>(null);
  // Browsers leave `mediaDevices` out on a page that is not a secure context.
  const [noCamera, setNoCamera] = useState(!navigator.mediaDevices);
  const [noReader, setNoReader] = useState(false);
  const found = useEffectEvent(onToken);
  const close = useEffectEvent(onClose);

  useEffect(() => {
    const onChange = () => {
      if (document.hidden) close();
    };
    document.addEventListener('visibilitychange', onChange);
    return () => document.removeEventListener('visibilitychange', onChange);
  }, []);

  useEffect(() => {
    if (noCamera || noReader) return;
    const paint = document.createElement('canvas').getContext('2d', { willReadFrequently: true });
    let stream: MediaStream | undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let decode: Decode | undefined;
    let over = false;

    const next = () => {
      try {
        const code = video.current && paint && decode && look(video.current, paint, decode);
        if (code && shouldSend(code.token, performance.now())) found(code);
      } finally {
        if (!over) timer = setTimeout(next, LOOK_MS);
      }
    };
    const stop = () => {
      over = true;
      clearTimeout(timer);
      for (const track of stream?.getTracks() ?? []) track.stop();
    };

    // The decoder is large: only a phone that scans loads it.
    import('./decode').then(
      (module) => {
        decode = module.decodeFrame;
      },
      () => {
        if (!over) setNoReader(true);
      },
    );
    navigator.mediaDevices.getUserMedia({ video: { facingMode: 'environment', width: { ideal: 1280 }, height: { ideal: 720 } } }).then(
      (got) => {
        stream = got;
        if (over || !video.current) return stop(); // closed while the browser was asking
        video.current.srcObject = got;
        next();
      },
      () => {
        if (!over) setNoCamera(true);
      },
    );
    return stop;
  }, [noCamera, noReader]);

  if (noCamera || noReader) {
    return (
      <Layer className="scan-layer scan-hint" onClose={onClose} aria-labelledby={id} aria-describedby={`${id}-text`}>
        <div className="scan-card scan-hint__card">
          <svg viewBox="0 0 64 64" aria-hidden="true" className="scan-hint__icon">
            <g fill="#4e5a6c" stroke="#0b0e13" strokeWidth={5}>
              <rect x={6} y={18} width={52} height={36} rx={8} />
              <rect x={22} y={10} width={20} height={12} rx={4} />
              <circle cx={32} cy={36} r={10} fill="#9BD8FF" />
            </g>
            <path d="M10 8 L54 58" stroke="#0b0e13" strokeWidth={12} strokeLinecap="round" />
            <path d="M10 8 L54 58" stroke="#ff3b30" strokeWidth={6} strokeLinecap="round" />
          </svg>
          <h2 id={id} className="scan-heading scan-hint__title">
            {t(noCamera ? 'scan.no_camera_title' : 'scan.no_reader_title')}
          </h2>
          <p id={`${id}-text`} className="scan-text">
            {t(noCamera ? 'scan.no_camera_text' : 'scan.no_reader_text')}
          </p>
          {/* A browser may keep a failed load, so only a new page tries it again. */}
          {!noCamera && (
            <Button tone="primary" size="l" className="scan-wide" autoFocus onClick={() => location.reload()}>
              {t('common.reload')}
            </Button>
          )}
          <Button tone={noCamera ? 'primary' : 'neutral'} size="l" className="scan-wide" autoFocus={noCamera} onClick={onClose}>
            {t(noCamera ? 'common.ok' : 'common.close')}
          </Button>
        </div>
      </Layer>
    );
  }

  return (
    <Layer className="scan-layer scan-camera" onClose={onClose} aria-labelledby={id} aria-describedby={`${id}-text`}>
      <video ref={video} className="scan-camera__video" autoPlay muted playsInline aria-hidden="true" />
      <div className="scan-camera__top">
        <Button tone="neutral" className="scan-camera__close" aria-label={t('scan.close')} onClick={onClose}>
          <svg viewBox="0 0 24 24" aria-hidden="true">
            <path d="M5 5 L19 19 M19 5 L5 19" stroke="currentColor" strokeWidth={4} strokeLinecap="round" />
          </svg>
        </Button>
        <h2 id={id} className="scan-heading outlined">
          {t('scan.title')}
        </h2>
      </div>
      <div className="scan-camera__middle">
        <div className="scan-camera__frame">
          <svg viewBox="0 0 350 350" aria-hidden="true">
            <g fill="none" stroke="#6CF0B0" strokeLinecap="round" strokeLinejoin="round">
              <path
                d="M0 50 V20 Q0 0 20 0 H50 M300 0 H330 Q350 0 350 20 V50 M350 300 V330 Q350 350 330 350 H300 M50 350 H20 Q0 350 0 330 V300"
                strokeWidth={7}
              />
              <path className="scan-camera__sweep" d="M24 175 H326" strokeWidth={4} />
            </g>
          </svg>
        </div>
      </div>
      <p id={`${id}-text`} className="scan-card scan-text" role="status">
        {connected ? bold(t('scan.hint')) : t('common.reconnecting')}
      </p>
    </Layer>
  );
}
