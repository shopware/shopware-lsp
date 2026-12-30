#define _GNU_SOURCE
#include <pthread.h>
#include <sched.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <time.h>
#include <unistd.h>
#include <fcntl.h>
static double now(){struct timespec t;clock_gettime(CLOCK_MONOTONIC,&t);return t.tv_sec*1e9+t.tv_nsec;}
static void pin(int c){cpu_set_t s;CPU_ZERO(&s);CPU_SET(c,&s);sched_setaffinity(0,sizeof s,&s);}
static int cmp(const void*a,const void*b){double x=*(double*)a,y=*(double*)b;return (x>y)-(x<y);}
#define MED(name,n,rep,code) do{double v[rep];for(int r=0;r<rep;r++){double t=now();for(int i=0;i<(n);i++){code;}v[r]=(now()-t)/(n);}qsort(v,rep,8,cmp);printf("PROBE %s %.1f ns\n",name,v[rep/2]);}while(0)
static void*nop(void*a){return a;}
static int pa[2],pb[2];static int cpu2;
static void*pong(void*a){pin(cpu2);char c;while(read(pa[0],&c,1)==1&&c)if(write(pb[1],&c,1)!=1)break;return 0;}
static volatile int stop;static void*spin(void*a){pin((int)(long)a);while(!stop);return 0;}
int main(){
 pin(0);
 MED("syscall",20000,21,syscall(SYS_getppid));
 size_t M=64<<20;
 MED("mmap_touch_unmap_4k_page",1,15,{char*p=mmap(0,M,3,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);madvise(p,M,MADV_NOHUGEPAGE);for(size_t k=0;k<M;k+=4096)p[k]=1;munmap(p,M);});
 MED("mprotect_flip",20000,11,{static char*p;if(!p){p=mmap(0,4096,3,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);p[0]=1;}mprotect(p,4096,1);mprotect(p,4096,3);p[0]=1;});
 {pthread_t t[2];stop=0;for(long k=0;k<2;k++)pthread_create(&t[k],0,spin,(void*)(k+1));
 MED("mprotect_flip_2_other_threads",20000,11,{static char*p;if(!p){p=mmap(0,4096,3,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);p[0]=1;}mprotect(p,4096,1);mprotect(p,4096,3);p[0]=1;});stop=1;for(int k=0;k<2;k++)pthread_join(t[k],0);}
 MED("thread_create_join_same_cpu",1000,11,{pthread_t t;pthread_create(&t,0,nop,0);pthread_join(t,0);});
 for(int c=0;c<2;c++){cpu2=c;if(pipe(pa)||pipe(pb))return 1;pthread_t t;pthread_create(&t,0,pong,0);char x=1;
  MED(c?"pipe_pingpong_other_cpu":"pipe_pingpong_same_cpu",5000,11,{if(write(pa[1],&x,1)!=1||read(pb[0],&x,1)!=1)return 1;});x=0;if(write(pa[1],&x,1)!=1)return 1;pthread_join(t,0);}
 {size_t n=(256<<20)/64;char*b=mmap(0,256<<20,3,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);size_t*ix=malloc(n*8);for(size_t i=0;i<n;i++)ix[i]=i;srand(1);for(size_t i=n-1;i>0;i--){size_t j=((size_t)rand())%i;size_t z=ix[i];ix[i]=ix[j];ix[j]=z;}for(size_t i=0;i<n;i++)*(void**)(b+i*64)=b+ix[i]*64;void**p=(void**)b;
 MED("memory_latency",1000000,5,p=*p);if(!p)return 1;
 char*d=mmap(0,256<<20,3,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);memset(d,1,256<<20);MED("memcpy_256MB",1,7,memcpy(d,b,256<<20));}
 {char f[]="/dev/shm/probeXXXXXX";int fd=mkstemp(f);char q[4096]={0};MED("shm_write_4k",5000,11,if(pwrite(fd,q,4096,(i%256)*4096)!=4096)return 1);MED("shm_create_unlink",2000,11,{int g=open("/dev/shm/probe-x",O_CREAT|O_RDWR,0600);if(write(g,q,4096)!=4096)return 1;close(g);unlink("/dev/shm/probe-x");});unlink(f);}
}
