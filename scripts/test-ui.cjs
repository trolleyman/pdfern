// Drives the web build with real mouse and keyboard input, and saves screenshots to look at.
//   scripts/build-web-app.sh; cp corpus/pdfjs/{tracemonkey,pr6531_1}.pdf dist/web/
//   python3 -m http.server 8765 --bind 127.0.0.1 -d dist/web
//   NODE_PATH=<node_modules with playwright> node scripts/test-ui.cjs <folder for screenshots>
// Headless Chrome crashes when it prints a PDF, whatever the page, so the print call is replaced.
const {chromium}=require('playwright');const S=process.argv[2];
(async()=>{const b=await chromium.launch({executablePath:'/usr/bin/google-chrome',args:['--ignore-gpu-blocklist','--use-angle=gl-egl']});
const c=await b.newContext({viewport:{width:1300,height:850},permissions:['clipboard-read','clipboard-write']});
const open=async(q)=>{const p=await c.newPage();p.on('console',m=>{const t=m.text();if(/panick|ERROR/.test(t))console.log(q,t.slice(0,300))});p.on('pageerror',e=>console.log(q,'ERR',String(e).slice(0,200)));await p.goto('http://127.0.0.1:8765/'+q);await p.waitForTimeout(2500);return p};
const clip=p=>p.evaluate(()=>navigator.clipboard.readText());
let p=await open('?file=tracemonkey.pdf');const shot=n=>p.screenshot({path:`${S}/${n}.png`});await shot('1open');
await p.mouse.dblclick(560,182);await p.waitForTimeout(200);await p.keyboard.press('Control+c');await p.waitForTimeout(300);console.log('word:',JSON.stringify(await clip(p)));
await p.mouse.move(480,420);await p.mouse.down();await p.mouse.move(600,440,{steps:5});await p.mouse.move(690,520,{steps:5});await p.mouse.up();await p.keyboard.press('Control+c');await p.waitForTimeout(300);console.log('drag:',JSON.stringify((await clip(p)).slice(0,200)));await shot('2select');
await p.keyboard.press('Control+f');await p.waitForTimeout(200);await p.keyboard.press('Control+a');await p.keyboard.type('trace tree');await p.waitForTimeout(1500);await shot('3find');await p.keyboard.press('Enter');await p.waitForTimeout(500);await shot('4next');await p.keyboard.press('Escape');
await p.keyboard.press('Control+a');await p.keyboard.press('Control+c');await p.waitForTimeout(1500);console.log('all:',(await clip(p)).length);
await p.keyboard.press('Escape');await p.keyboard.press('End');await p.waitForTimeout(900);await shot('5end');
await p.mouse.move(500,120);await p.keyboard.down('Control');for(let i=0;i<8;i++)await p.mouse.wheel(0,-120);await p.keyboard.up('Control');await p.waitForTimeout(1500);await shot('6zoom');
await p.keyboard.press('Control+2');await p.keyboard.press('F4');await p.waitForTimeout(900);await shot('7fit');
await p.evaluate(()=>{window.printed=0;window.print=()=>{};const g=Object.getOwnPropertyDescriptor(HTMLIFrameElement.prototype,'contentWindow');Object.defineProperty(HTMLIFrameElement.prototype,'contentWindow',{get(){return{focus(){},print(){window.asked=1}}}});new MutationObserver(()=>{const f=document.getElementById('print');if(f)window.printed=f.src}).observe(document.body,{childList:true})});
await p.keyboard.press('Control+p');await p.waitForTimeout(800);console.log('print frame:',await p.evaluate(()=>[window.printed,window.asked]));await p.close();
p=await open('?file=pr6531_1.pdf');await shot('8locked');await p.keyboard.type('nope');await p.keyboard.press('Enter');await p.waitForTimeout(500);await shot('9wrong');await p.keyboard.type('asdfasdf');await p.keyboard.press('Enter');await p.waitForTimeout(1000);await shot('10unlocked');await p.close();
p=await open('');await shot('11welcome');const [fc]=await Promise.all([p.waitForEvent('filechooser',{timeout:5000}),p.keyboard.press('Control+o')]);await fc.setFiles('dist/web/tracemonkey.pdf');await p.waitForTimeout(1500);await shot('12chosen');
await b.close()})().catch(e=>{console.log('FAIL',e);process.exit(1)});
