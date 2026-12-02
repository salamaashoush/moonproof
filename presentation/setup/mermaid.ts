import { defineMermaidSetup } from '@slidev/types'

export default defineMermaidSetup(() => {
  return {
    theme: 'dark',
    themeVariables: {
      darkMode: true,
      background: 'transparent',
      primaryColor: '#1e1b4b',
      primaryTextColor: '#f1f5f9',
      primaryBorderColor: '#818cf8',
      lineColor: '#5eead4',
      secondaryColor: '#0f172a',
      tertiaryColor: '#0b1120',
      clusterBkg: 'rgba(15, 23, 42, 0.55)',
      clusterBorder: 'rgba(129, 140, 248, 0.35)',
      fontFamily: 'Inter, sans-serif',
      fontSize: '12px',
    },
    flowchart: {
      curve: 'basis',
      nodeSpacing: 26,
      rankSpacing: 34,
      padding: 10,
      useMaxWidth: true,
    },
  }
})
