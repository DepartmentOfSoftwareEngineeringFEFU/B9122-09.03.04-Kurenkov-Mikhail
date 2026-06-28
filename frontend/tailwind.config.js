/** @type {import('tailwindcss').Config} */
// Палитра «диспетчерская / торговый терминал»: тёплый near-black, off-white,
// один сигнальный янтарь + семантические цвета статусов (RunStatus/ImageStatus).
export default {
    darkMode: ["class"],
    content: ["./index.html", "./src/**/*.{ts,tsx,js}", "../examples/**/*.{ts,tsx}"],
  theme: {
  	extend: {
  		colors: {
  			// Переключаемые токены берутся из CSS-переменных (см. styles.css):
  			// `:root` — тёмная тема, `:root.light` — светлая. Статусные цвета и
  			// destructive фиксированы (семантика одинакова на обоих фонах).
  			background: 'rgb(var(--bg) / <alpha-value>)',
  			foreground: 'rgb(var(--ink) / <alpha-value>)',
  			border: 'var(--line)',
  			input: 'var(--line-strong)',
  			ring: 'rgb(var(--signal-dim) / <alpha-value>)',
  			muted: 'rgb(var(--muted) / <alpha-value>)',
  			primary: {
  				DEFAULT: 'rgb(var(--signal) / <alpha-value>)',
  				foreground: '#0e0d0b'
  			},
  			destructive: '#e5564e',
  			bg: {
  				DEFAULT: 'rgb(var(--bg) / <alpha-value>)',
  				raised: 'rgb(var(--bg-raised) / <alpha-value>)',
  				inset: 'rgb(var(--bg-inset) / <alpha-value>)',
  				hover: 'rgb(var(--bg-hover) / <alpha-value>)'
  			},
  			line: {
  				DEFAULT: 'var(--line)',
  				strong: 'var(--line-strong)'
  			},
  			ink: {
  				DEFAULT: 'rgb(var(--ink) / <alpha-value>)',
  				dim: 'rgb(var(--ink-dim) / <alpha-value>)',
  				faint: 'rgb(var(--ink-faint) / <alpha-value>)'
  			},
  			signal: {
  				DEFAULT: 'rgb(var(--signal) / <alpha-value>)',
  				dim: 'rgb(var(--signal-dim) / <alpha-value>)',
  				glow: 'var(--signal-glow)'
  			},
  			state: {
  				queued: '#8a8f98',
  				scheduling: '#5b9dd9',
  				building: '#f5a623',
  				running: '#3ddc84',
  				paused: '#d9b54b',
  				succeeded: '#5fbf6a',
  				failed: '#e5564e',
  				cancelled: '#6b655c'
  			}
  		},
  		fontFamily: {
  			ui: [
  				'Hanken Grotesk Variable',
  				'system-ui',
  				'sans-serif'
  			],
  			mono: [
  				'IBM Plex Mono',
  				'ui-monospace',
  				'monospace'
  			],
  			display: [
  				'Fraunces',
  				'Georgia',
  				'serif'
  			]
  		},
  		borderRadius: {
  			DEFAULT: '3px',
  			sm: 'calc(var(--radius) - 4px)',
  			lg: 'var(--radius)',
  			md: 'calc(var(--radius) - 2px)'
  		},
  		keyframes: {
  			'rise-in': {
  				'0%': {
  					opacity: '0',
  					transform: 'translateY(6px)'
  				},
  				'100%': {
  					opacity: '1',
  					transform: 'translateY(0)'
  				}
  			},
  			'pulse-dot': {
  				'0%,100%': {
  					opacity: '1'
  				},
  				'50%': {
  					opacity: '0.35'
  				}
  			}
  		},
  		animation: {
  			'rise-in': 'rise-in 0.34s cubic-bezier(0.2,0.7,0.2,1) both',
  			'pulse-dot': 'pulse-dot 1.4s ease-in-out infinite'
  		}
  	}
  },
  plugins: [require("tailwindcss-animate")],
};
