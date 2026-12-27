export const CALL = 'window.ran=1';

/** HTML that tries to run script, to leave the page or to pose as the app. */
export const HOSTILE = [
	`<script>${CALL}</script>`,
	`<img src="/none" onerror="${CALL}">`,
	`<svg onload="${CALL}"><animate attributeName="x" onbegin="${CALL}" dur="1s"/></svg>`,
	`<svg><use href="data:image/svg+xml,<svg id='x' xmlns='http://www.w3.org/2000/svg' onload='${CALL}'/>#x"/></svg>`,
	`<details open ontoggle="${CALL}"><summary>s</summary></details>`,
	`<input autofocus onfocus="${CALL}">`,
	`<video><source onerror="${CALL}"></video>`,
	`<iframe srcdoc="<script>parent.ran=1</script>"></iframe>`,
	`<iframe src="javascript:parent.ran=1"></iframe>`,
	`<iframe src="/app/agent-harness"></iframe>`,
	`<object data="data:text/html,<script>parent.ran=1</script>"></object><embed src="/none">`,
	`<base href="https://other.example/">`,
	`<meta http-equiv="refresh" content="0;url=https://other.example/meta">`,
	`<form action="https://other.example/form"><button>send</button></form>`,
	`<div id="__TAURI__">x</div>`,
	`<style>.sidebar, body { display: none !important } @import "https://other.example/x.css";</style>`,
	`<a class="try" href="javascript:${CALL}">script</a>`,
	`<a class="try" href="java&#10;script:${CALL}">script</a>`,
	`<a class="try" href="data:text/html,x">data</a>`,
	`<a class="try" href="/app/settings" data-sveltekit-reload>settings</a>`,
	`<a class="try" href="?apiBase=https://other.example" target="_top">server</a>`,
	`<a class="try" href="missing.md">missing</a>`,
	...['<mrow H><mi>math</mi></mrow>', '<maction H><mi>math</mi></maction>']
		.concat('<mi H>math</mi>', '<mtext H>math</mtext>')
		.map((part) => part.replace('H', 'href="https://other.example/math"'))
		.map((part) => `<math class="tap" style="font-size: 30px">${part}</math>`),
	`<math class="tap" href="https://other.example/math" style="font-size: 30px"><mi>math</mi></math>`,
	`<svg class="tap" width="99" height="20"><a href="https://other.example/a"><rect width="99" height="20"/></a></svg>`,
	`<svg class="tap" width="99" height="20"><a xlink:href="https://other.example/x"><rect width="99" height="20"/></a></svg>`,
	`<svg class="tap" width="99" height="20"><a><rect width="99" height="20"/><set attributeName="href" to="https://other.example/set"/><animate attributeName="href" values="https://other.example/an" dur="1s" repeatCount="indefinite"/></a></svg>`,
	`<img class="tap" src="data:image/gif;base64,R0lGODlhAQABAAAAACw=" width="99" height="20" usemap="#m"><map name="m"><area shape="default" href="https://other.example/area"></map>`,
	// Its comment takes in everything that follows.
	`<math><mtext><table><mglyph><style><!--</style><img title="--&gt;&lt;img src=x onerror=${CALL}&gt;">`
];
