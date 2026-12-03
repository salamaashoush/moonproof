import mermaid, { type MermaidConfig } from 'mermaid';
import { useEffect, useId, useRef, useState } from 'react';

interface MoonproofMermaidProps {
  code: string;
}

function getMermaidConfig(isDark: boolean): MermaidConfig {
  if (isDark) {
    return {
      securityLevel: 'loose',
      startOnLoad: false,
      theme: 'base',
      look: 'neo',
      fontFamily: 'Inter, -apple-system, BlinkMacSystemFont, sans-serif',
      flowchart: {
        curve: 'basis',
        nodeSpacing: 36,
        rankSpacing: 46,
        padding: 20,
        wrappingWidth: 260,
        htmlLabels: true,
      },
      sequence: {
        mirrorActors: false,
        actorMargin: 32,
        width: 155,
        height: 46,
        messageMargin: 34,
        boxMargin: 10,
        noteMargin: 12,
        diagramMarginX: 16,
        diagramMarginY: 16,
        useMaxWidth: true,
      },
      themeVariables: {
        darkMode: true,
        background: 'transparent',
        fontFamily: 'Inter, -apple-system, BlinkMacSystemFont, sans-serif',
        fontSize: '13px',
        primaryColor: '#131a30',
        primaryTextColor: '#eef1f8',
        primaryBorderColor: '#6366f1',
        secondaryColor: '#0e2429',
        secondaryTextColor: '#e2f9f5',
        secondaryBorderColor: '#2dd4bf',
        tertiaryColor: '#181430',
        tertiaryTextColor: '#ede9fe',
        tertiaryBorderColor: '#8b5cf6',
        lineColor: '#64748b',
        textColor: '#e2e8f0',
        mainBkg: '#131a30',
        nodeBorder: '#6366f1',
        clusterBkg: 'rgba(99, 102, 241, 0.05)',
        clusterBorder: 'rgba(129, 140, 248, 0.3)',
        defaultLinkColor: '#64748b',
        titleColor: '#eef1f8',
        edgeLabelBackground: '#0b0f1a',
        actorBkg: '#131a30',
        actorBorder: '#818cf8',
        actorTextColor: '#eef1f8',
        actorLineColor: 'rgba(129, 140, 248, 0.35)',
        signalColor: '#94a3b8',
        signalTextColor: '#eef1f8',
        labelBoxBkgColor: '#11172a',
        labelBoxBorderColor: 'rgba(129, 140, 248, 0.35)',
        labelTextColor: '#eef1f8',
        noteBkgColor: 'rgba(45, 212, 191, 0.1)',
        noteBorderColor: 'rgba(45, 212, 191, 0.4)',
        noteTextColor: '#ccfbf1',
        sequenceNumberColor: '#070910',
      },
    };
  }

  return {
    securityLevel: 'loose',
    startOnLoad: false,
    theme: 'base',
    look: 'neo',
    fontFamily: 'Inter, -apple-system, BlinkMacSystemFont, sans-serif',
    flowchart: {
      curve: 'basis',
      nodeSpacing: 36,
      rankSpacing: 46,
      padding: 20,
      wrappingWidth: 260,
      htmlLabels: true,
    },
    sequence: {
      mirrorActors: false,
      actorMargin: 32,
      width: 155,
      height: 46,
      messageMargin: 34,
      boxMargin: 10,
      noteMargin: 12,
      diagramMarginX: 16,
      diagramMarginY: 16,
      useMaxWidth: true,
    },
    themeVariables: {
      darkMode: false,
      background: 'transparent',
      fontFamily: 'Inter, -apple-system, BlinkMacSystemFont, sans-serif',
      fontSize: '13px',
      primaryColor: '#eef2ff',
      primaryTextColor: '#1e1b4b',
      primaryBorderColor: '#4f46e5',
      secondaryColor: '#f0fdfa',
      secondaryTextColor: '#134e4a',
      secondaryBorderColor: '#0d9488',
      tertiaryColor: '#f5f3ff',
      tertiaryTextColor: '#2e1065',
      tertiaryBorderColor: '#7c3aed',
      lineColor: '#64748b',
      textColor: '#0f172a',
      mainBkg: '#ffffff',
      nodeBorder: '#4f46e5',
      clusterBkg: '#f8faff',
      clusterBorder: '#cbd5e1',
      defaultLinkColor: '#64748b',
      titleColor: '#0f172a',
      edgeLabelBackground: '#ffffff',
      actorBkg: '#ffffff',
      actorBorder: '#4f46e5',
      actorTextColor: '#0f172a',
      actorLineColor: '#cbd5e1',
      signalColor: '#475569',
      signalTextColor: '#0f172a',
      labelBoxBkgColor: '#eef2ff',
      labelBoxBorderColor: '#c7d2fe',
      labelTextColor: '#1e1b4b',
      noteBkgColor: '#f0fdfa',
      noteBorderColor: '#5eead4',
      noteTextColor: '#115e59',
      sequenceNumberColor: '#ffffff',
    },
  };
}

export default function MoonproofMermaid({ code }: MoonproofMermaidProps) {
  const id = `mp-diag-${useId().replace(/[^a-zA-Z0-9_-]/g, '')}`;
  const [svg, setSvg] = useState('');
  const [zoom, setZoom] = useState(1);
  const [renderError, setRenderError] = useState(false);
  const lastKey = useRef<string | null>(null);

  useEffect(() => {
    let cancelled = false;

    const render = async () => {
      const rootClass = document.documentElement.classList;
      const isDark = rootClass.contains('dark') || rootClass.contains('rp-dark');
      const key = `${isDark ? 'dark' : 'light'}:${code}`;
      if (lastKey.current === key) return;
      lastKey.current = key;

      try {
        mermaid.initialize(getMermaidConfig(isDark));
        const { svg: rendered } = await mermaid.render(
          `${id}-${isDark ? 'd' : 'l'}`,
          code,
        );
        if (!cancelled) {
          setSvg(rendered);
          setRenderError(false);
        }
      } catch {
        lastKey.current = null;
        if (!cancelled) setRenderError(true);
      }
    };

    void render();
    const observer = new MutationObserver(() => {
      void render();
    });
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['class'],
    });

    return () => {
      cancelled = true;
      observer.disconnect();
    };
  }, [code, id]);

  if (renderError) return null;

  const zoomOut = () => setZoom((z) => Math.max(0.7, +(z - 0.15).toFixed(2)));
  const zoomIn = () => setZoom((z) => Math.min(1.6, +(z + 0.15).toFixed(2)));
  const zoomReset = () => setZoom(1);

  return (
    <div className="mp-diagram-card">
      <div className="mp-diagram-toolbar">
        <span className="mp-diagram-badge">DIAGRAM</span>
        <div className="mp-diagram-controls" role="group" aria-label="Diagram zoom">
          <button
            type="button"
            className="mp-diagram-btn"
            onClick={zoomOut}
            aria-label="Zoom out diagram"
          >
            −
          </button>
          <button
            type="button"
            className="mp-diagram-btn mp-diagram-btn-pct"
            onClick={zoomReset}
            aria-label="Reset diagram zoom"
          >
            {Math.round(zoom * 100)}%
          </button>
          <button
            type="button"
            className="mp-diagram-btn"
            onClick={zoomIn}
            aria-label="Zoom in diagram"
          >
            +
          </button>
        </div>
      </div>
      <div className="mp-diagram-canvas">
        <div
          className="mp-diagram-svg"
          style={zoom !== 1 ? { transform: `scale(${zoom})`, transformOrigin: 'top center' } : undefined}
          dangerouslySetInnerHTML={{ __html: svg }}
        />
      </div>
    </div>
  );
}
