"""Generate an original WAV and a small silent VP8 animation, decode both,
then check timestamp links before and after an isolated native kernel rewrite.
"""
import argparse
import json
import math
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import wave

sys.dont_write_bytecode=True
from api_native import BOX, ROOT, kernel_api, post

DOC="20261208000000-doc0001"
AUDIO="assets/test-20261208000001-snd0001.wav"
VIDEO="assets/test-20261208000002-vid0001.webm"
TITLE="本地媒体"
SAMPLE=Path(BOX)/(DOC+".sy")


def create_media(root):
    (root/"assets").mkdir(parents=True)
    rate=16000
    with wave.open(str(root/AUDIO),"wb") as wav:
        wav.setparams((1,2,rate,0,"NONE","not compressed"))
        samples=bytearray()
        for i in range(8*rate):
            t=i/rate
            hz=[261.63,329.63,392,523.25][int(t)%4]
            amp=math.sin(math.pi*(t%1))**2
            samples.extend(struct.pack("<h",round(1400*amp*math.sin(2*math.pi*hz*t))))
        wav.writeframes(samples)
    # Synthetic moving color bands, no external assets or network inputs.
    raw=bytearray()
    for frame in range(72):
        for y in range(90):
            for x in range(160):
                raw.extend(((x+frame*3)%256,(y*2+frame)%256,145 if x<frame*2 else 65))
    ffmpeg=["ffmpeg","-nostdin","-loglevel","error","-xerror"]
    subprocess.run([*ffmpeg,"-f","rawvideo","-pixel_format","rgb24","-video_size","160x90",
                    "-framerate","12","-i","pipe:0","-c:v","libvpx","-pix_fmt","yuv420p","-threads","1",
                    "-g","12","-b:v","120k","-an",root/VIDEO],input=raw,check=True,timeout=20)
    for path in [root/AUDIO,root/VIDEO]:
        subprocess.run([*ffmpeg,"-i",path,"-f","null","-"],check=True,timeout=20)


def seed(root,failures=False):
    create_media(root)
    conf=root/BOX/".siyuan"
    conf.mkdir(parents=True)
    (conf/"conf.json").write_text(json.dumps({"name":"媒体笔记","closed":False}))
    def block(kind,index,**data):
        key=f"202612081100{index:02d}-part{index:03d}"
        return {"Type":kind,"ID":key,"Properties":{"id":key,"updated":key[:14]},**data}
    nodes=[
        block("NodeAudio",1,Data=f'<audio controls="controls" src="{AUDIO}"></audio>'),
        block("NodeVideo",2,Data=f'<video controls="controls" src="{VIDEO}#t=1"></video>'),
        block("NodeParagraph",3,Children=[{"Type":"NodeTextMark","TextMarkType":"a",
            "TextMarkAHref":AUDIO+"#t=1.25,2.75","TextMarkTextContent":"片段示例"}])]
    if failures:
        (root/"assets/bad.wav").write_text("not audio")
        for i,path in enumerate(["assets/missing.wav","assets/bad.wav","https://example.invalid/a.wav"],4):
            nodes.append(block("NodeAudio",i,Data=f'<audio controls src="{path}"></audio>'))
        other="20261208000000-doc0002"
        (root/BOX/(other+".sy")).write_text(json.dumps({"Type":"NodeDocument","ID":other,"Spec":"2",
            "Properties":{"id":other,"type":"doc","title":"另一篇","updated":other[:14]},
            "Children":[block("NodeParagraph",20,Children=[{"Type":"NodeText","Data":"切换后检查清理"}])]}))
        (conf/"sort.json").write_text(json.dumps({DOC:1,other:2}))
    (root/SAMPLE).write_text(json.dumps({"Type":"NodeDocument","Spec":"2","ID":DOC,
        "Properties":{"id":DOC,"type":"doc","title":TITLE,"updated":DOC[:14]},
        "Children":nodes},ensure_ascii=False))


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app",type=Path,default=ROOT.parent/"siyuanVIP/app")
    parser.add_argument("--kernel",type=Path,default=ROOT.parent/".siyuan-dev/SiYuan-Kernel")
    args=parser.parse_args()
    cargo=["cargo","run","--offline","--locked","--no-default-features","--example","media_interop","--"]
    with tempfile.TemporaryDirectory(prefix="media-") as work:
        folder=Path(work)
        source,data=folder/"source",folder/"workspace/data"
        data.parent.mkdir()
        seed(source)
        before=(source/SAMPLE).read_bytes()
        subprocess.run([*cargo,source,data],check=True,cwd=ROOT)
        nodes=json.loads((data/SAMPLE).read_bytes())["Children"]
        assert len(nodes)==4
        with kernel_api(folder,args.app,args.kernel.resolve()) as base:
            def api(endpoint,**body):
                result=post(base,endpoint,body)
                assert result["code"]==0,result
                return result["data"]
            for node,expected in zip(nodes,[AUDIO,VIDEO+"#t=1",AUDIO+"#t=1.25,2.75",AUDIO+"#t=1.777"]):
                dom=api("block/getBlockDOM",id=node["ID"])["dom"]
                assert expected in dom,(expected,dom[:650])
            api("attr/setBlockAttrs",id=DOC,attrs={"custom-media-check":"checked"})
            for _ in range(100):
                if "custom-media-check" in (data/SAMPLE).read_text():
                    break
                time.sleep(0.1)
            else:
                raise AssertionError("kernel did not rewrite the disposable document")
        assert (source/SAMPLE).read_bytes()==before
        assert all((data/key).read_bytes()==(source/key).read_bytes() for key in (VIDEO,AUDIO))
        clean=folder/"rewritten"
        shutil.copytree(data/BOX,clean/BOX)
        shutil.copytree(source/"assets",clean/"assets")
        subprocess.run([*cargo,clean],check=True,cwd=ROOT)
        print("WAV, VP8, timestamp links and native persistence verified.")


if __name__=="__main__":
    main()
