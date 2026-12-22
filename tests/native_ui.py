"""TRun-specific private-desktop tests, using the pinned public aitools helper.

Does not exercise physical keyboard, Narrator, or consent to UAC.
"""
import argparse
import ctypes as C
from ctypes import wintypes as W
import json
import os
from pathlib import Path
import sys
import shutil
import tempfile
import time

def main():
    ap=argparse.ArgumentParser()
    ap.add_argument("--exe",type=Path,required=True)
    ap.add_argument("--probe",type=Path,required=True)
    ap.add_argument("--harness",type=Path,required=True)
    a=ap.parse_args()
    sys.path.insert(0,str(a.harness.resolve()))
    from offscreen_win32 import TestDesktop, _message, api, U, ENUM, get_class
    get_item=api(U,"GetDlgItem",W.HWND,W.HWND,C.c_int)
    post=api(U,"PostMessageW",W.BOOL,W.HWND,W.UINT,C.c_size_t,C.c_ssize_t)
    rect=api(U,"GetWindowRect",W.BOOL,W.HWND,C.POINTER(W.RECT))
    is_window=api(U,"IsWindow",W.BOOL,W.HWND)
    enum_children=api(U,"EnumChildWindows",W.BOOL,W.HWND,ENUM,C.c_ssize_t)
    get_id=api(U,"GetDlgCtrlID",C.c_int,W.HWND)
    def control(hwnd,i):
        h=get_item(hwnd,i)
        assert h, f"Missing control {i}"
        return h
    def put(hwnd,i,value):
        h=control(hwnd,i)
        buf=C.create_unicode_buffer(value)
        _message(h,0x000C,0,C.addressof(buf))
    def text(hwnd,i):
        h=control(hwnd,i);b=C.create_unicode_buffer(65536)
        _message(h,0x000D,len(b),C.addressof(b))
        return b.value
    def click(hwnd,i):_message(control(hwnd,i),0x00F5)
    def key(hwnd,i,vk):assert post(control(hwnd,i),0x0100,vk,0)
    def await_condition(fn,label,seconds=8):
        end=time.monotonic()+seconds
        while time.monotonic()<end:
            if fn():return
            time.sleep(.05)
        raise AssertionError(f"Timed out: {label}")
    def count(hwnd,tree):return _message(control(hwnd,101),0x1105 if tree else 0x018B)
    exe=a.exe.resolve(strict=True);probe=a.probe.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="trun-native-") as temp:
        root=Path(temp);data=root/"Data";data.mkdir()
        bin_dir=root/"Portable bin";bin_dir.mkdir()
        exe=Path(shutil.copy2(exe,bin_dir/"TRun.exe"));probe=Path(shutil.copy2(probe,bin_dir/"Native probe.exe"))
        receipt=root/"actual launch.txt"
        catalog={"schema_version":1,"items":[{"id":"folder","kind":"folder","label":"Utility folder"},
         {"id":"probe","kind":"app","label":"Synthetic launch","parent_id":"folder","target":str(probe),
         "args":f'"{receipt}" "space and unicode 🚀"',"working_dir":str(root),"env_overrides":{"TRUN_NATIVE_PROBE":"native environment"}}]}
        path=data/"catalog.json";path.write_text(json.dumps(catalog),encoding="utf-8")
        with TestDesktop() as desk:
            manager=desk.start(exe,"--manager","--data-dir",data,"--select","probe",cwd=root)
            hwnd=desk.window(manager,"TRunCatalogWindow",10)
            await_condition(lambda:count(hwnd,True)==2,"seed tree")
            assert text(hwnd,120)=="Synthetic launch"
            # User-facing controls must fit the window, and not overlap the footer.
            bounds=W.RECT();assert rect(hwnd,C.byref(bounds))
            for i in (100,101,103,104,105,106,107,108,109,110,111,120,121,122,123,124,125,126,127,128,129,130,131,132,102):
                r=W.RECT();assert rect(control(hwnd,i),C.byref(r))
                assert bounds.left<=r.left<r.right<=bounds.right and bounds.top<=r.top<r.bottom<=bounds.bottom,(i,tuple((r.left,r.top,r.right,r.bottom)),tuple((bounds.left,bounds.top,bounds.right,bounds.bottom)))
            put(hwnd,120,"Renamed utility")
            click(hwnd,107)
            click(hwnd,108)
            await_condition(lambda:json.loads(path.read_text())["items"][1]["label"]=="Renamed utility","save edited label")
            assert (data/"catalog.bak1").exists()
            click(hwnd,109)
            click(hwnd,108)
            await_condition(lambda:json.loads(path.read_text())["items"][1]["label"]=="Synthetic launch","undo save")
            click(hwnd,110)
            click(hwnd,108)
            await_condition(lambda:json.loads(path.read_text())["items"][1]["label"]=="Renamed utility","redo save")
            click(hwnd,104)
            await_condition(lambda:count(hwnd,True)==3,"add folder")
            put(hwnd,120,"New native folder");click(hwnd,107);click(hwnd,108)
            await_condition(lambda:any(i["label"]=="New native folder" for i in json.loads(path.read_text())["items"]),"save folder")
            # Native picker is a real Win32 common dialog, canceled on the owned desktop.
            assert post(hwnd,0x0111,103,0)
            dialog=desk.window(manager,"#32770",5);assert post(dialog,0x0010,0,0)
            await_condition(lambda:not is_window(dialog),"picker closes")
            await_condition(lambda:count(hwnd,True)==3,"cancel add app")
            # Select the synthetic probe through the actual file dialog.
            assert post(hwnd,0x0111,103,0)
            dialog=desk.window(manager,"#32770",5)
            edits=[]
            @ENUM
            def child(h,_):
                cls=C.create_unicode_buffer(128)
                get_class(h,cls,len(cls))
                if cls.value=="Edit":edits.append((h,get_id(h)))
                return True
            enum_children(dialog,child,0)
            edit=next((h for h,i in edits if i in (0x480,0x47c)),None)
            if edit is None and len(edits)==1:edit=edits[0][0]
            assert edit, f"Filename edit not located; edit IDs {[i for _,i in edits]}"
            buf=C.create_unicode_buffer(probe.name)
            _message(edit,0x000C,0,C.addressof(buf))
            ok=get_item(dialog,1);assert ok
            assert post(dialog,0x0111,1,ok)
            try: await_condition(lambda:not is_window(dialog),"picker completes")
            except AssertionError:
                vals=[]
                @ENUM
                def report(h,_):
                    cls=C.create_unicode_buffer(128);get_class(h,cls,len(cls));t=C.create_unicode_buffer(1024)
                    try: _message(h,0x000D,len(t),C.addressof(t))
                    except OSError: pass
                    vals.append((cls.value,get_id(h),t.value));return True
                enum_children(dialog,report,0)
                print("Owned picker controls:",vals)
                raise
            await_condition(lambda:count(hwnd,True)==4,"add app from file picker")
            click(hwnd,108)
            await_condition(lambda:len(json.loads(path.read_text())["items"])==4,"save picked app")
            targets=[i.get("target") for i in json.loads(path.read_text())["items"] if i.get("target")]
            assert sum(os.path.samefile(t,probe) for t in targets)==2, targets
            # Remove the newly added catalog entry; the target itself must stay.
            assert post(hwnd,0x0111,111,0)
            confirm=desk.window(manager,"#32770",5);yes=get_item(confirm,6);assert yes;assert post(yes,0x00F5,0,0)
            await_condition(lambda:not is_window(confirm),"delete confirmation closes")
            await_condition(lambda:count(hwnd,True)==3,"remove picked app")
            click(hwnd,108)
            assert probe.exists()
            await_condition(lambda:len(json.loads(path.read_text())["items"])==3,"save removal")
            put(hwnd,100,"Renamed")
            _message(hwnd,0x0111,(0x0300<<16)|100,control(hwnd,100))
            await_condition(lambda:count(hwnd,True)==2,f"tree filtering with parent; count={count(hwnd,True)} status={text(hwnd,102)}")
            assert text(hwnd,120)=="Renamed utility"
            # Parent selection moves the existing app to the root; undo restores it.
            parent=control(hwnd,124)
            _message(parent,0x014E,0,0)
            _message(hwnd,0x0111,(1<<16)|124,parent)
            click(hwnd,107);click(hwnd,108)
            await_condition(lambda:next(i for i in json.loads(path.read_text())["items"] if i["id"]=="probe")["parent_id"] is None,"move app to root")
            click(hwnd,109);click(hwnd,108)
            await_condition(lambda:next(i for i in json.loads(path.read_text())["items"] if i["id"]=="probe")["parent_id"]=="folder","undo parent move")
            desk.message(manager,"TRunCatalogWindow",0x0010)
            assert desk.wait(manager,10000)==0
            # Fresh process reads saved state, then popup performs actual launch.
            popup=desk.start(exe,"--popup","--data-dir",data,cwd=root)
            hwnd=desk.window(popup,"TRunCatalogWindow",10)
            await_condition(lambda:count(hwnd,False)==1,"popup lists only apps")
            put(hwnd,100,"ren uti")
            await_condition(lambda:count(hwnd,False)==1,"fuzzy ranking")
            # Enter on the Manage button must never run the highlighted application.
            key(hwnd,106,0x0D)
            await_condition(lambda:bool(get_item(hwnd,120)),"Manage button Enter opens manager")
            assert not receipt.exists(), "Manage Enter unexpectedly launched the selected app"
            click(hwnd,106)
            await_condition(lambda:count(hwnd,False)==1,"back to popup after Manage")
            key(hwnd,100,0x0D)
            await_condition(receipt.exists,"native Enter launch")
            lines=receipt.read_text(encoding="utf-8").splitlines()
            assert lines[:2]==["space and unicode 🚀","native environment"] and os.path.samefile(lines[2],root)
            key(hwnd,100,0x71)
            await_condition(lambda:bool(get_item(hwnd,120)),"F2 switches to manager")
            assert text(hwnd,120)=="Renamed utility"
            click(hwnd,106)
            await_condition(lambda:bool(get_item(hwnd,106)) and not get_item(hwnd,120),"switch back")
            key(hwnd,100,0x1B)
            assert desk.wait(popup,10000)==0
            assert (data/"ui.json").exists()
    print("PASS: native manager layout, catalog editing, save/backup, undo/redo, folder, picker cancel and selection, catalog-only removal, parent move/undo, search, restart, popup Enter launch with environment/working directory, F2 and Escape.")

if __name__=="__main__":main()
