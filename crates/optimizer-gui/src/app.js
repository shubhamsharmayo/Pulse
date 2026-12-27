'use strict';
const $ = id => document.getElementById(id);
const paths = {
  dashboard:'M3 3H10V10H3ZM14 3H21V10H14ZM3 14H10V21H3ZM14 14H21V21H14Z',
  processes:'M3 12H7L10 4 14 20 17 12H21',
  memory:'M2 6H22V17H2ZM6 10V13M10 10V13M14 10V13M18 10V13M6 17V19M10 17V19M14 17V19M18 17V19',
  cpu:'M6 5H18Q19 5 19 6V18Q19 19 18 19H6Q5 19 5 18V6Q5 5 6 5M9 9H15V15H9ZM9 2V5M15 2V5M19 9H22M19 15H22M9 19V22M15 19V22M2 9H5M2 15H5',
  activity:'M3 4V9H8M3.4 9A9 9 0 1 1 3.5 15M12 7V12L15.5 14',
  settings:'M10 3L14 3 14.7 5.3 17 6.5 19.5 6 21.5 9.5 19.7 11.3 19.7 13 21.5 15 19.5 18.5 17 18 14.7 19.3 14 21.5 10 21.5 9.3 19.3 7 18 4.5 18.5 2.5 15 4.3 13 4.3 11 2.5 9.5 4.5 6 7 6.5 9.3 5.3ZM15.3 12.2a3.3 3.3 0 1 0-6.6 0 3.3 3.3 0 1 0 6.6 0',
  refresh:'M20 10A8.2 8.2 0 0 0 6 6L3.5 9M3.5 4V9H8.5M4 14A8.2 8.2 0 0 0 18 18L20.5 15M20.5 20V15H15.5',
  monitor:'M4 4H20Q22 4 22 6V15Q22 17 20 17H4Q2 17 2 15V6Q2 4 4 4M12 17V21M8 21H16',
  bolt:'M14 2 4 13H11L9.5 22 20 10.5H13Z',
  right:'M4 12H20M14 6L20 12 14 18', down:'M12 4V20M6 14L12 20 18 14',up:'M12 20V4M6 10L12 4 18 10',
  layers:'M12 3 2 8 12 13 22 8ZM2 12.5 12 17.5 22 12.5M2 17 12 22 22 17',
  search:'M17 10a7 7 0 1 0-14 0 7 7 0 1 0 14 0M15 15L21 21',
  close:'M6 6L18 18M6 18L18 6',check:'M4 12L9 17 20 6',
  shield:'M12 2Q17 5 21 5V10Q21 18 12 22 3 18 3 10V5Q7 5 12 2M8 12 11 15 16 9',
  app:'M3 4H21V20H3ZM3 9H21M6 6.5H7'
};
const icon = key => `<svg class="ico" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${paths[key]}"/></svg>`;
const esc = text => String(text).replace(/[&<>"']/g,c=>({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const labels = {dashboard:'Dashboard',processes:'Processes',memory:'Memory cleaner',cpu:'CPU optimizer',activity:'Activity log',settings:'Settings'};
const policies = {alert:'Alert only',below_normal:'Below normal priority',eco_qos:'Efficiency mode',idle_and_eco_qos:'Idle priority + efficiency mode'};
const nav = key => `<button data-page="${key}">${icon(key)}${labels[key]}</button>`;
$('nav').innerHTML = `<h3>Overview</h3>${nav('dashboard')}${nav('processes')}${nav('activity')}<h3>Tools</h3>${nav('memory')}${nav('cpu')}`;
for(const node of document.querySelectorAll('[data-i]')) node.outerHTML = icon(node.dataset.i);
for(const btn of document.querySelectorAll('aside button')) {
  btn.title = labels[btn.dataset.page];
  btn.setAttribute('aria-label',btn.title);
}
const dialog = $('dialog');
const images = new Map(), historyLog = [], samples = [];
let data, pending, queuedSave, timer, page = 'dashboard', order = 'ram', descending = true;
const plural = n => n===1?'process':'processes';
const gb = bytes => (bytes / 1073741824).toFixed(1);
const bytes = n => n >= 1073741824 ? gb(n)+' GiB' : (n / 1048576).toFixed(1)+' MiB';
const pct = n => n == null ? '—' : n.toFixed(1)+'%';
const time = ms => new Date(ms).toLocaleTimeString();
const eligible = p => data.ram.includes(p.id) || data.cpu.includes(p.id);
const protectedApp = p => !['background','known_hog'].includes(p.category);
const empty = (key,title,text) => `<div class="empty">${icon(key)}<h3>${title}</h3>${text}</div>`;

// Draw a static mesh once. Only the small plots below it represent measurements.
function drawWave() {
  let art = `<defs>
    <linearGradient id="ink" x2="1" y2="0">
      <stop stop-color="#07ac86"/><stop offset=".37" stop-color="#20f9a6"/>
      <stop offset=".65" stop-color="#83ffda"/><stop offset="1" stop-color="#12cdd7"/>
    </linearGradient>
    <filter id="glow" x="-30%" y="-80%" width="160%" height="260%"><feGaussianBlur stdDeviation="10"/></filter>
    <pattern id="dots" width="15" height="15" patternUnits="userSpaceOnUse"><circle cx="1" cy="1" r=".8" fill="#7affde" opacity=".17"/></pattern>
  </defs><rect width="720" height="210" fill="url(#dots)"/>`;
  const curve = t => `M-5 ${170+40*t} C140 ${150-142*t} 186 ${73+143*t} 323 ${121+6*t} S470 ${-35+148*t} 574 ${44+77*t} S717 ${217-198*t} 790 ${52-78*t}`;
  art += `<g fill="none" stroke="url(#ink)"><path d="${curve(.25)}" stroke-width="23" opacity=".18" filter="url(#glow)"/>`;
  for(let n=0;n<=65;n++){
    const t=n/65;
    art += `<path d="${curve(t)}" stroke-width="${n%8===0?1.1:.7}" opacity="${.18+.52*Math.pow(1-t,2)}"/>`;
  }
  for(let n=0;n<40;n++) {
    const t=n/40;
    art += `<path d="M50 ${154+110*t} C230 ${75+150*t} 340 ${241-135*t} 485 ${119+22*t} S665 ${-19+220*t} 752 ${48+142*t}" opacity="${.26-.15*t}" stroke-width=".85" stroke-dasharray="1 4"/>`;
  }
  art+='</g>';
  for(let n=0;n<175;n++) {
    const x=110+(n*197)%620,y=(n*83+n*n*2)%219;
    art+=`<circle cx="${x}" cy="${y}" r="${n%11===0?1.45:.78}" fill="#8fffe3" opacity="${.15+.6*(n%5)/5}"/>`;
  }
  $('wave').innerHTML=art;
}
drawWave();

function loadIcons(batch) {
  if(!Object.keys(batch).length) return;
  const canvas=document.createElement('canvas');
  canvas.width=canvas.height=32;
  const ctx=canvas.getContext('2d');
  for(const [key,pixels] of Object.entries(batch)) {
    const image=ctx.createImageData(32,32);
    pixels.forEach((p,i)=>{
      const a=p>>>24, factor=a?255/a:0;
      image.data.set([((p>>16)&255)*factor, ((p>>8)&255)*factor, (p&255)*factor, a],i*4);
    });
    ctx.putImageData(image,0,0);
    images.set(Number(key),canvas.toDataURL());
  }
}
function appName(p) {
  const img=images.get(p.icon);
  return `<div class="row name">${img?`<img alt="" src="${img}">`:`<div class="appFallback">${icon('app')}</div>`}
    <span title="${esc(p.name)}">${esc(p.name)}</span></div>`;
}
function spark(key,tone) {
  const values=samples.map(s=>s[key]).filter(n=>n!=null);
  if(values.length<2) return '';
  const min=Math.min(...values), max=Math.max(...values);
  const range=Math.max(max-min,key==='cpu'?10:key==='memory'?2:6);
  const y = n=>23-((n-(min+max)/2)/range)*36;
  const coords=values.map((n,i)=>[114*i/Math.max(1,values.length-1),y(n)]);
  let line='M0 '+coords[0][1];
  for(let i=1;i<coords.length;i++){
    const [x,v]=coords[i], [last,u]=coords[i-1], mid=(x+last)/2;
    line+=` C${mid} ${u},${mid} ${v},${x} ${v}`;
  }
  return `<svg class="spark" viewBox="0 0 120 52" preserveAspectRatio="none" aria-hidden="true">
    <defs><linearGradient id="fill${key}" x2="0" y2="1"><stop stop-color="${tone}" stop-opacity=".24"/><stop offset="1" stop-color="${tone}" stop-opacity="0"/></linearGradient></defs>
    <path d="${line} L114 52 H0Z" fill="url(#fill${key})"/>
    <path d="${line}" fill="none" stroke="${tone}" stroke-linecap="round" stroke-width="1.75" vector-effect="non-scaling-stroke"/>
    <circle cx="114" cy="${coords.at(-1)[1]}" r="2.5" fill="${tone}"/></svg>`;
}
function card(key,title,num,sub,tone) {
  return `<div class="stat" style="--tone:${tone}">
    <div class="statHead"><span class="tile">${icon(key)}</span>${title}</div>
    <div class="number">${num}</div><small>${sub}</small>${spark(key,tone)}</div>`;
}
function dashboard(){
  const n = data.processes.filter(eligible).length;
  const m = data.memory, usage = samples.at(-1).memory;
  $('headline').textContent = n?'Ready to optimize':'System checked';
  $('summary').textContent = n?`${n} background ${plural(n)} ${n===1?'matches':'match'} your optimization rules.`:'No background processes currently match your rules.';
  const quick = document.querySelector('[data-review="quick"]');
  quick.disabled=false;
  quick.innerHTML = n?icon('bolt')+'Quick optimize':icon('refresh')+'Scan again';
  $('stats').innerHTML =
    card('cpu','CPU usage',data.usage==null?'—':Math.round(data.usage)+'<span>%</span>',data.cores+' logical cores','#50e5b2')+
    card('memory','Memory',Math.round(usage)+'<span>%</span>',gb(m.used_physical_bytes)+' / '+gb(m.total_physical_bytes)+' GiB used','#b19aff')+
    card('layers','Processes',data.processes.length,data.processes.filter(protectedApp).length+' protected','#68b5ff');
  table(true);
}
function badge(p) {
  const [style,text] = p.tracked?['tracked','CPU adjusted']:p.active?['active','Foreground']:
    protectedApp(p)?['safe','Protected']:eligible(p)?['eligible','Eligible']:['','Background'];
  return `<span class="badge ${style}">${text}</span>`;
}
function table(top) {
  const search = $('search').value.toLowerCase().trim(), filter = $('filter').value;
  let rows = data.processes.filter(p=>top || (
    (p.name.toLowerCase().includes(search) || String(p.pid).includes(search)) &&
    (filter==='all'|| (filter==='eligible'&&eligible(p)) || (filter==='protected'&&protectedApp(p)) || (filter==='tracked'&&p.tracked))
  ));
  rows.sort((a,b)=>(descending?-1:1)*(order==='name'?a.name.localeCompare(b.name):a[order]-b[order]) || a.pid-b.pid);
  if(top) rows=rows.slice(0,5);
  else $('count').textContent = rows.length+' '+plural(rows.length);
  const head=(key,label)=>`<th aria-sort="${key===order?(descending?'descending':'ascending'):'none'}">
    <button data-sort="${key}" class="${key===order?'selected':''}">${label}${key===order?icon(descending?'down':'up'):''}</button></th>`;
  const id=top?'top':'full';
  const focus=$(id).querySelector(':focus')?.dataset.sort;
  $(id).innerHTML=`<table><thead><tr>${head('name','Process name')}${head('pid','PID')}${head('cpu','CPU')}${head('ram','Memory')}<th>Status</th></tr></thead>
    <tbody>${rows.map(p=>`<tr><td>${appName(p)}</td><td>${p.pid}</td><td>${data.usage==null?'—':pct(p.cpu)}</td><td>${bytes(p.ram)}</td><td>${badge(p)}</td></tr>`).join('')}</tbody></table>`+
    (rows.length?'':empty('search','No matching processes','Try another name or filter.'));
  if(focus) $(id).querySelector(`[data-sort="${focus}"]`)?.focus({preventScroll:true});
}

function actionRows(list, kind, checkable=false) {
  return list.map(p=>{
    const value = kind==='ram'?bytes(p.ram):kind==='cpu'?pct(p.avg)+' avg':'Restore';
    const contents=`${appName(p)}<span class="muted">PID ${p.pid}</span><span class="rowValue">${value}</span>`;
    return checkable?`<label class="choice"><input type="checkbox" name="${kind}" value="${p.id}" checked>${contents}</label>`:
        `<div class="row">${contents}</div>`;
  }).join('');
}
function tool(kind) {
  const ram=kind==='ram', config=data.config;
  const list=data[kind].map(id=>data.processes.find(p=>p.id===id));
  const rec=data.entries;
  const title=ram?bytes(data.memory.available_physical_bytes)+' available':policies[config.cpu.default_action];
  const info=ram?`Trim background working sets of at least ${config.ram.min_process_working_set_mb} MiB, up to ${config.ram.max_processes_per_pass} processes per pass. Apps may reload pages as needed.`:
    `Review background processes using at least ${config.cpu.throttle_threshold_percent}% CPU over a ${config.general.cpu_window_secs}s rolling window for ${config.cpu.sustained_secs}s. CPU changes stay active until restored or the process exits.`;
  const note=ram?(data.cooldown?'Memory cleanup is cooling down. The list will refresh automatically.':'No background processes meet the memory threshold.'):
    (data.paused?'CPU optimization is paused while a full-screen app is active.':'No background processes meet the sustained CPU threshold.');
  $(ram?'memory':'cpu').innerHTML = `<div class="panel block">
    <h2>${title}</h2><p>${info}</p><div class="actions">
      <button class="primary" data-review="${kind}" ${list.length?'':'disabled'}>${icon(ram?'memory':'cpu')}Review ${ram?'cleanup':'CPU actions'}</button>
      <button data-page="settings">${icon('settings')}Edit rules</button>
    </div></div>
    ${ram?'':`<div class="panel list"><div class="panelTop"><h2>Restore CPU settings · ${rec.length}</h2>
    <button data-review="restore" ${rec.length?'':'disabled'}>${icon('activity')}Undo all</button></div>
    ${rec.length?actionRows(rec,'restore'):'<p class="block">No pending CPU changes in the restore journal.</p>'}</div>`}
    <div class="panel list"><div class="panelTop"><h2>Eligible processes · ${list.length}</h2><small>${ram?'Working set':'Rolling CPU'}</small></div>
    ${list.length?actionRows(list,kind):empty('shield','Nothing to optimize',note)}</div>`;
}
function preferences() {
  const {general,ram,cpu,safety}=data.config;
  const field=(label,key,val,min,max,step=1)=>`<label>${label}<input type="number" required name="${key}" min="${min}" max="${max}" step="${step}" value="${val}"></label>`;
  $('settings').innerHTML=`<form id="prefs">
    <div class="block panel"><h2>Monitoring</h2>
      <div class="fields">${field('Refresh interval (seconds)','interval',general.poll_interval_secs,1,60)}
        <label class="toggle"><input type="checkbox" name="pause" ${general.pause_on_fullscreen?'checked':''}>Pause CPU optimization in full screen</label>
      </div></div>
    <div class="block panel"><h2>Optimization rules</h2>
      <div class="fields">
      ${field('Minimum working set (MiB)','minimum',ram.min_process_working_set_mb,1,65536)}
      ${field('Maximum processes per cleanup','maximum',ram.max_processes_per_pass,1,200)}
      ${field('CPU threshold (%)','threshold',cpu.throttle_threshold_percent,0.1,100,'any')}
      ${field('Sustained CPU load (seconds)','sustain',cpu.sustained_secs,0,3600)}
      <label>CPU action<select name="action">${Object.entries(policies).map(([key,text])=>`<option value="${key}" ${cpu.default_action===key?'selected':''}>${text}</option>`).join('')}</select></label>
      </div></div>
    <div class="block panel"><h2>Protected apps</h2><p>Pulse skips these apps, foreground apps and critical Windows processes.</p>
      <label class="wide">Executable names, one per line<textarea rows="5" name="protected" spellcheck="false">${esc(safety.user_allowlist.join('\n'))}</textarea></label></div>
    <div class="actions"><small>Shared with the CLI in optimizer.toml</small><button type="reset">Discard edits</button><button class="primary">Save settings</button></div>
  </form>`;
  $('prefs').onsubmit=e=>{
    e.preventDefault();
    const prefs=Object.fromEntries(new FormData(e.target));
    for(const k of ['interval','minimum','maximum','threshold','sustain']) prefs[k]=Number(prefs[k]);
    prefs.pause=!!prefs.pause;
    prefs.protected=[...new Set(prefs.protected.split(/\r?\n/).map(s=>s.trim()).filter(Boolean))];
    send({type:'save',prefs});
  };
}
function logs(){
  $('activity').innerHTML=`<div class="panel block"><h2>Current session</h2>
    <p>Optimization results and saved settings appear here until you close Pulse. Pending CPU changes are stored separately in the restore journal.</p>
    <div class="actions"><button data-page="cpu">${icon('activity')}View restore journal (${data.entries.length})</button></div></div>`+
    (historyLog.length?historyLog.map(item=>`<details class="panel log"><summary>${esc(item.title)} · ${item.time}</summary>${item.lines.map(s=>`<p>${esc(s)}</p>`).join('')}</details>`).join(''):
    `<div class="panel">${empty('activity','No activity yet','Run an optimization or save settings to see results here.')}</div>`);
}
function render(refreshForm=false) {
  if(!data) return;
  $('pc').textContent=data.computer;
  $('deviceInfo').textContent=`Windows · ${data.cores} logical cores`;
  if(page==='dashboard') dashboard();
  if(page==='processes') table(false);
  if(page==='cpu'||page==='memory') tool(page==='cpu'?'cpu':'ram');
  if(page==='activity' && (refreshForm || !$('activity').children.length || $('activity').dataset.count!==String(data.entries.length))) {
    logs();
    $('activity').dataset.count=String(data.entries.length);
  }
  if(page==='settings' && (refreshForm || !$('prefs'))) preferences();
}
function go(dest){
  page=dest;
  $('heading').textContent=labels[page];
  for(const el of document.querySelectorAll('main>section')) el.hidden=el.id!==page;
  for(const el of document.querySelectorAll('aside button')) {
    if(el.dataset.page===page) el.setAttribute('aria-current','page');
    else el.removeAttribute('aria-current');
  }
  document.querySelector('main').scrollTop=0;
  render(page==='activity');
}
function modal(title,body,actions) {
  dialog.innerHTML=`<div class="panelTop"><h2 id="dialogTitle">${esc(title)}</h2>
    <button class="square" data-dismiss aria-label="Close">${icon('close')}</button></div>
    <div class="dialogBody">${body}</div><footer>${actions}</footer>`;
  if(!dialog.open) dialog.showModal();
}
function review(mode) {
  if(!data || pending && pending!=='sample') return;
  const restore=mode==='restore';
  const groups = restore?['restore']:mode==='quick'?['ram','cpu']:[mode];
  let body='', trim=false, cpu=false;
  for(const kind of groups) {
    const rows = restore?data.entries:data[kind].map(id=>data.processes.find(p=>p.id===id));
    if(!rows.length) continue;
    if(kind==='ram') trim=true;
    if(kind==='cpu') cpu=true;
    const title = restore?'Original CPU settings':kind==='ram'?'Trim memory':policies[data.config.cpu.default_action];
    body+=`<div class="groupTitle">${title} (${rows.length})${restore?'':`<label><input type="checkbox" checked data-group="${kind}">All</label>`}</div>`+actionRows(rows,kind,!restore);
  }
  if(!body) return send({type:'sample'});
  const note = restore?'Restore all saved priorities and efficiency settings. Entries for closed apps will be removed.':
      (trim?'Memory figures show current usage. Actual savings vary. Trimming cannot be undone. ':'')+
      (cpu?(data.config.cpu.default_action==='alert'?'Alerts do not change CPU settings.':'You can undo CPU changes in CPU optimizer.'):'');
  modal(restore?'Restore CPU settings?':'Review optimization',`<p>${note}</p>`+body,
    `<small id="selected"></small><button data-dismiss>Cancel</button><button class="primary" id="confirm">${restore?'Restore all':'Apply selected'}</button>`);
  const ids=kind=>Array.from(dialog.querySelectorAll(`input[name="${kind}"]:checked`),el=>el.value);
  const keys=data.entries.map(p=>p.id);
  const update=()=>{
    for(const group of dialog.querySelectorAll('[data-group]')){
      const n=ids(group.dataset.group).length;
      group.checked=n===dialog.querySelectorAll(`input[name="${group.dataset.group}"]`).length;
      group.indeterminate=n>0 && !group.checked;
    }
    const n=restore?keys.length:ids('ram').length+ids('cpu').length;
    $('selected').textContent=n+' selected';
    $('confirm').disabled=!n || !!pending;
  };
  dialog.onchange=e=>{
    const group=e.target.dataset.group;
    if(group) for(const box of dialog.querySelectorAll(`input[name="${group}"]`)) box.checked=e.target.checked;
    update();
  };
  update();
  $('confirm').onclick=()=> {
    const req=restore?{type:'restore',keys}:{type:'apply',ram:ids('ram'),cpu:ids('cpu')};
    dialog.close();
    send(req);
  };
}
function schedule(replyFailed) {
  clearTimeout(timer);
  let delay=Math.min(60,Math.max(1,data?.config.general.poll_interval_secs??3))*1000;
  if(data?.usage===null && !replyFailed) delay=900;
  if(document.hidden) delay=Math.max(10000,delay);
  timer=setTimeout(()=>send({type:'sample'}),delay);
}
function send(request) {
  if(pending){
    if(request.type==='save' && pending==='sample') {
      queuedSave=request;
      $('prefs').inert=true;
    }
    return;
  }
  clearTimeout(timer);
  pending=request.type;
  if(request.type==='save') $('prefs').inert=true;
  if(request.type!=='sample') $('status').textContent='Working…';
  $('refresh').disabled=true;
  window.ipc.postMessage(JSON.stringify(request));
}
window.receive=reply=>{
  const action=pending;
  pending=null;
  if(action==='save') $('prefs').inert=false;
  $('refresh').disabled=false;
  $('refresh').classList.remove('busy');
  $('error').hidden=!reply.error;
  $('error').textContent=reply.error??'';
  $('light').classList.toggle('off',!!reply.error);
  $('status').textContent=reply.error?'Check failed':'Live monitoring';
  if(reply.error && action!=='sample') {
    document.querySelector('main').scrollTop=0;
    modal('Action failed','<p>'+esc(reply.error)+'</p>','<button data-dismiss>Close</button>');
  }
  if(reply.report) {
    const {title,lines}=reply.report;
    historyLog.unshift({title,lines,time:time(Date.now())});
    historyLog.splice(100);
    modal(title,`<div class="log">${lines.map(line=>`<p>${esc(line)}</p>`).join('')}</div>`,'<button class="primary" data-dismiss>Done</button>');
  }
  if(reply.data) {
    data=reply.data;
    loadIcons(reply.icons);
    $('status').title='Updated '+time(data.time);
    samples.push({cpu:data.usage,memory:100*data.memory.used_physical_bytes/data.memory.total_physical_bytes,layers:data.processes.length});
    if(samples.length>35) samples.shift();
    render(action==='save'||page==='activity'&&!!reply.report);
  }
  if($('confirm')) dialog.dispatchEvent(new Event('change'));
  if(queuedSave) {
    const save=queuedSave;
    queuedSave=null;
    send(save);
  } else schedule(!!reply.error);
};
document.addEventListener('click',event=>{
  const b=event.target.closest('button');
  if(!b) return;
  if(b.hasAttribute('data-dismiss')) dialog.close();
  if(b.dataset.page) go(b.dataset.page);
  if(b.dataset.sort && data){
    descending=order===b.dataset.sort?!descending:b.dataset.sort!=='name';
    order=b.dataset.sort;
    table(page==='dashboard');
  }
  if(b.dataset.review) review(b.dataset.review);
});
dialog.addEventListener('close',()=>{dialog.onchange=null;dialog.replaceChildren()});
$('search').oninput=$('filter').onchange=()=>{if(data) table(false)};
$('refresh').onclick=()=>{$('refresh').classList.add('busy');send({type:'sample'})};
document.addEventListener('visibilitychange',()=>{if(!document.hidden) send({type:'sample'})});
go('dashboard');
send({type:'sample'});

