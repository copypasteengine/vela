#!/usr/bin/env python3
import subprocess,os,json,time,uuid,pathlib,socket,re
import argparse,sys,tempfile
parser=argparse.ArgumentParser(description='macOS native UI smoke test; build with smoke,tauri/custom-protocol first')
parser.add_argument('--binary',type=pathlib.Path,required=True)
parser.add_argument('--core',type=pathlib.Path,required=True)
parser.add_argument('--driver',type=pathlib.Path,required=True)
parser.add_argument('--out',type=pathlib.Path,required=True)
args=parser.parse_args()
if sys.platform!='darwin':parser.error('requires macOS Accessibility permissions')
args.out.mkdir(parents=True,exist_ok=True)
root=pathlib.Path(tempfile.mkdtemp(prefix='data-',dir=args.out.resolve()))
rid=str(uuid.uuid4());eid=str(uuid.uuid4())
(root/'environments.json').write_text(json.dumps({'version':1,'corePath':str(args.core.resolve()),'routes':[{'id':rid,'name':'本地验证线路','source':'原生验收测试','selected':'test','proxies':[{'name':'test','type':'http','server':'127.0.0.1','port':9}],'attachments':{}}],'environments':[{'id':eid,'name':'日常开发','mode':'native','routeId':rid,'timezone':'Asia/Shanghai','language':'zh-CN','browserPath':'','workdir':''}]}))
log=open(args.out/'native.log','w');app=subprocess.Popen([str(args.binary.resolve())],env={**os.environ,'VELA_ENV_SMOKE_ROOT':str(root)},stdout=log,stderr=log)
(args.out/'pid').write_text(str(app.pid))
driver=str(args.driver.resolve())
def ax(*args):return subprocess.check_output([driver,str(app.pid),*args],text=True)
try:
 for i in range(60):
  time.sleep(.2)
  if app.poll() is not None:raise RuntimeError('app exited')
  try:
   dump=ax('dump')
   if '启动环境' in dump:break
  except subprocess.CalledProcessError:pass
 else:raise RuntimeError('native window did not load')
 (args.out/'window.json').write_text(dump)
 print('native window loaded',app.pid,flush=True)
 print(ax('press','启动环境'),flush=True);time.sleep(1)
 dump=ax('dump');assert '停止环境' in dump,dump
 print(ax('press','打开终端'),flush=True);time.sleep(1)
 dump=ax('dump');assert '环境交互终端' in dump or 'terminal' in dump.lower(),dump
 print('native terminal opened',flush=True)
 print(ax('press','环境概览'),flush=True)
 samples=[]
 for i in range(5):
  samples.append(subprocess.check_output(['ps','-p',str(app.pid),'-o','pid=,rss=,%cpu='],text=True).strip());time.sleep(1)
 (args.out/'resources.json').write_text(json.dumps(samples))
 print(ax('press','停止环境'),flush=True);time.sleep(.5)
 print('native stop passed',flush=True)
 print(ax('press','启动环境'),flush=True);time.sleep(1)
 config=(root/'environments'/eid/'runtime/gateway.yaml').read_text()
 port=int(re.search(r'mixed-port: (\d+)',config).group(1))
 with socket.create_connection(('127.0.0.1',port),timeout=1):pass
 app.kill();app.wait(timeout=5)
 stopped=False
 for _ in range(30):
  try:
   with socket.create_connection(('127.0.0.1',port),timeout=.2):pass
  except OSError:stopped=True;break
  time.sleep(.1)
 assert stopped,'gateway survived GUI crash'
 print('gateway stops after GUI crash',flush=True)
finally:
 if app.poll() is None:
  try:ax('close')
  except Exception:app.terminate()
 try:app.wait(timeout=10)
 except subprocess.TimeoutExpired:app.kill();app.wait()
 log.close()
