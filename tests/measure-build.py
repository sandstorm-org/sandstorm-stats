import subprocess, time, os, resource
p=subprocess.Popen(['bash','.sandstorm/build.sh'])
peak_rss=0
minimum_available=10**20
while p.poll() is None:
    rss=0
    for name in os.listdir('/proc'):
        if not name.isdigit(): continue
        try:
            comm=open('/proc/'+name+'/comm').read().strip()
            if comm in ('rustc','cargo','cc1','cc','ld','rust-lld'):
                for line in open('/proc/'+name+'/status'):
                    if line.startswith('VmRSS:'): rss+=int(line.split()[1])
        except OSError: pass
    peak_rss=max(peak_rss,rss)
    for line in open('/proc/meminfo'):
        if line.startswith('MemAvailable:'):minimum_available=min(minimum_available,int(line.split()[1]))
    time.sleep(.2)
print('Build exit:',p.returncode,'sampled compiler/linker peak RSS (KiB):',peak_rss,'minimum guest MemAvailable (KiB):',minimum_available)
raise SystemExit(p.returncode)
