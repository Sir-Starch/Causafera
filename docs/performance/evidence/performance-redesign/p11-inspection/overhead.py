import subprocess, json, shutil, statistics
B='./target/release/examples/inspection_cost'
rows=[]
for sample in range(9):
    for mode in ('plain','observed','inspected'):
        d='target/zz-inspect'; shutil.rmtree(d,ignore_errors=True)
        out=subprocess.run([B,d,mode,'300'],capture_output=True,text=True,check=True).stdout
        rows.append(json.loads(out)); shutil.rmtree(d)
for r in rows: print(json.dumps(r))
