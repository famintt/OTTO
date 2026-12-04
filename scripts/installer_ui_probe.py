import argparse,ctypes,json,sys,time
sys.stdout.reconfigure(encoding='utf-8')
from ctypes import wintypes as w
u=ctypes.WinDLL('user32',use_last_error=True)
CB=ctypes.WINFUNCTYPE(w.BOOL,w.HWND,w.LPARAM)
u.EnumWindows.argtypes=[CB,w.LPARAM]
u.EnumChildWindows.argtypes=[w.HWND,CB,w.LPARAM]
u.GetWindowThreadProcessId.argtypes=[w.HWND,ctypes.POINTER(w.DWORD)]
u.GetWindowTextLengthW.argtypes=[w.HWND]
u.GetWindowTextW.argtypes=[w.HWND,w.LPWSTR,ctypes.c_int]
u.GetClassNameW.argtypes=[w.HWND,w.LPWSTR,ctypes.c_int]
u.GetDlgCtrlID.argtypes=[w.HWND]
u.IsWindowVisible.argtypes=[w.HWND]
u.IsWindowEnabled.argtypes=[w.HWND]
u.IsWindow.argtypes=[w.HWND]
u.PostMessageW.argtypes=[w.HWND,w.UINT,w.WPARAM,w.LPARAM]
u.SendMessageW.argtypes=[w.HWND,w.UINT,w.WPARAM,w.LPARAM]
u.SendMessageW.restype=w.LPARAM
u.GetWindowRect.argtypes=[w.HWND,ctypes.POINTER(w.RECT)]
u.SetForegroundWindow.argtypes=[w.HWND]
def text(h):
 b=ctypes.create_unicode_buffer(u.GetWindowTextLengthW(h)+1)
 u.GetWindowTextW(h,b,len(b));return b.value
def pidof(h):
 p=w.DWORD();u.GetWindowThreadProcessId(h,ctypes.byref(p));return p.value
def info(h):
 c=ctypes.create_unicode_buffer(256);u.GetClassNameW(h,c,256)
 r=w.RECT();u.GetWindowRect(h,ctypes.byref(r))
 return dict(hwnd=int(h),pid=pidof(h),cls=c.value,id=u.GetDlgCtrlID(h),text=text(h),visible=bool(u.IsWindowVisible(h)),enabled=bool(u.IsWindowEnabled(h)),checked=u.SendMessageW(h,0xF0,0,0) if c.value=='Button' else None,rect=[r.left,r.top,r.right,r.bottom])
def main():
 p=argparse.ArgumentParser();p.add_argument('--action',choices=['snapshot','click','capture'],default='snapshot');p.add_argument('--pid',type=int);p.add_argument('--hwnd',type=int);p.add_argument('--output');p.add_argument('--wait-seconds',type=float,default=0);a=p.parse_args()
 if a.action=='snapshot':
  rows=[]
  @CB
  def visit(h,l):
   title=text(h)
   if u.IsWindowVisible(h) and ((a.pid and pidof(h)==a.pid) or (not a.pid and title in ['OTTO 安装','OTTO Setup','OTTO 卸载','OTTO Uninstall'])):
    row=info(h);children=[]
    @CB
    def child(c,l):
     children.append(info(c));return True
    u.EnumChildWindows(h,child,0);row['children']=children;rows.append(row)
   return True
  deadline=time.monotonic()+min(a.wait_seconds,30)
  while True:
   rows.clear();u.EnumWindows(visit,0)
   if rows or time.monotonic()>=deadline:break
   time.sleep(0.2)
  print(json.dumps(rows,ensure_ascii=False))
 else:
  if not a.pid or not a.hwnd or not u.IsWindow(a.hwnd) or pidof(a.hwnd)!=a.pid:raise SystemExit('window identity mismatch')
  if a.action=='click':
   row=info(a.hwnd)
   if row['cls']!='Button' or not row['visible'] or not row['enabled']:raise SystemExit('target is not a visible enabled button')
   if not u.PostMessageW(a.hwnd,0xF5,0,0):raise ctypes.WinError(ctypes.get_last_error())
   print(json.dumps(dict(posted=True,target=row),ensure_ascii=False))
  else:
   if not a.output or not a.output.lower().replace('/','\\').startswith('d:\\ai\\dsh\\otto\\release-candidate\\') or not a.output.lower().endswith('.png'):raise SystemExit('capture destination must be a PNG in release-candidate')
   from PIL import ImageGrab
   u.SetForegroundWindow(a.hwnd);row=info(a.hwnd);ImageGrab.grab(bbox=tuple(row['rect']),all_screens=True).save(a.output)
   print(json.dumps(dict(capture=a.output,target=row),ensure_ascii=False))
if __name__=='__main__':main()
