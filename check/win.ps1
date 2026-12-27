$ErrorActionPreference = "Continue"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type @"
using System; using System.Runtime.InteropServices; using System.Text; using System.Collections.Generic;
public class W {
 [StructLayout(LayoutKind.Sequential)] public struct R { public int L,T,Rr,B; }
 [StructLayout(LayoutKind.Sequential)] public struct P { public int X,Y; }
 public delegate bool E(IntPtr h, IntPtr l);
 [DllImport("user32.dll")] static extern bool EnumWindows(E e, IntPtr l);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
 [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out R r);
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] public static extern void mouse_event(uint f,int x,int y,int d,IntPtr e);
 [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(P p);
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 public static string At(int x,int y){ var s=new StringBuilder(99); P p; p.X=x;p.Y=y; GetClassName(WindowFromPoint(p),s,99); return s.ToString(); }
 public static List<int[]> All(){ var o=new List<int[]>(); EnumWindows((h,l)=>{ var s=new StringBuilder(99); GetClassName(h,s,99); if(s.ToString()=="termimon"&&IsWindowVisible(h)){R r;GetWindowRect(h,out r);o.Add(new[]{r.L,r.T,r.Rr,r.B});} return true;},IntPtr.Zero); o.Sort((a,b)=>b[3]-a[3]); return o; }
}
"@
[W]::SetProcessDPIAware() | Out-Null
$D="$env:APPDATA\termimon"; mkdir -Force $D | Out-Null; copy check\partner.json $D
'{"place":"Desktop","size":"Large","visible":true,"automatic":false}' | Out-File -Encoding ascii "$D\settings.json"
$exe="$PWD\target\release\termimon.exe"
function Shot($n){ $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; $g=[System.Drawing.Graphics]::FromImage($i); $g.CopyFromScreen(0,0,0,0,$i.Size); $m=New-Object System.IO.MemoryStream; $i.Save($m,[System.Drawing.Imaging.ImageFormat]::Jpeg); $t=[Convert]::ToBase64String($m.ToArray()); for($k=0;$k -lt $t.Length;$k+=3000){ "IMG-win-$n " + $t.Substring($k,[Math]::Min(3000,$t.Length-$k)) } }
function List(){ "area $([System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea) front $([W]::GetForegroundWindow())"; foreach($w in [W]::All()){ "  window $w" } }
function Pick($n){ $a=[W]::All(); if($a.Count -eq 0){ return @(0,0,1,1) }; if($n -eq "pet"){ ,$a[0] } else { ,$a[$a.Count-1] } }
function Go($n,$x,$y){ $r=Pick $n; $script:px=[int]($r[0]+($r[2]-$r[0])*$x); $script:py=[int]($r[1]+($r[3]-$r[1])*$y); [W]::SetCursorPos($px,$py)|Out-Null; Start-Sleep -m 100 }
function Click($n,$x,$y,$d=2,$u=4){ Go $n $x $y; [W]::mouse_event($d,0,0,0,0); Start-Sleep -m 100; [W]::mouse_event($u,0,0,0,0); Start-Sleep -m 100 }
& $exe; "start $LASTEXITCODE"; Start-Sleep 3; List; Shot 1
Go pet 0.5 0.6; "centre: $([W]::At($px,$py))"; Go pet 0.02 0.02; "corner: $([W]::At($px,$py))"
function Poke($d,$u){ for($i=0;$i -lt 8;$i++){ $x=if($i%2){0.65}else{0.35}; Click pet $x 0.65 $d $u; Start-Sleep -m 500; if([W]::All().Count -gt 1){ "  try $i"; break } } }
Poke 2 4; List; Shot 2; Start-Sleep 5
Poke 8 16; Go menu 0.5 0.3; Start-Sleep -m 400; List; Shot 3
Click menu 0.5 0.3; Start-Sleep 8; List; Shot 4
Get-CimInstance Win32_Process -Filter "Name='termimon.exe'" | Select ProcessId,ParentProcessId,CommandLine | Out-String
Poke 8 16; Click menu 0.5 0.9; Start-Sleep 1
"left: $((Get-CimInstance Win32_Process -Filter "Name='termimon.exe'" | ? CommandLine -like '*desktop-pet*' | measure).Count)"
Get-Process termimon -ErrorAction SilentlyContinue | Stop-Process
