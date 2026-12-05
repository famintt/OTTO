import android.app.Activity;
import android.content.Context;
import android.content.Intent;
import android.net.VpnService;
import android.os.ParcelFileDescriptor;
import com.famintt.otto.OttoVpn;
import com.famintt.otto.OttoVpnService;
import com.famintt.otto.OttoOtter;
import io.otterproxy.android.OtterProxy;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicInteger;

public class AndroidContracts {
  static int checks;
  static void ok(boolean v,String m) { checks++; if(!v) throw new AssertionError(m); }
  static void rejected(Runnable action,String m) { try { action.run(); throw new AssertionError(m); } catch(IllegalStateException expected) { checks++; } }
  static class Pending {
    final AtomicInteger result=new AtomicInteger(-999);
    final Thread thread; final long generation;
    Pending(Context c) throws Exception {
      thread=new Thread(() -> result.set(OttoVpn.requestStart(c)));
      thread.start();
      Intent i=c.starts.poll(2,TimeUnit.SECONDS);
      if(i==null) throw new AssertionError("service request missing");
      generation=i.getLongExtra("generation",0);
    }
    int done(long timeout) throws Exception { thread.join(timeout); ok(!thread.isAlive(),"request waiter stuck"); return result.get(); }
  }
  public static void main(String[] args) throws Exception {
    // No real library is loaded: this runtime contains only the stub OtterProxy.
    ok(OttoOtter.start("otter://first",17800)==17800,"first native handle");
    OtterProxy.port=17801;
    ok(OttoOtter.start("otter://second",17801)==17801,"second distinct-port native handle");
    ok(OttoOtter.isActive(17800) && OttoOtter.isActive(17801) && !OttoOtter.isActive(17802),"multi-handle port ownership mismatch");
    int before=OtterProxy.starts, stopped=OtterProxy.stops;
    rejected(() -> OttoOtter.start("otter://dup",17800),"duplicate-port start replaced existing handle");
    ok(OtterProxy.starts==before && OtterProxy.stops==stopped,"duplicate-port rejection touched native handle");
    // Partial stop failure: stops healthy handles and preserves failed handle ownership for retry
    OtterProxy.failStopHandle=2;
    rejected(() -> OttoOtter.stop(),"partial stop failure swallowed");
    ok(!OttoOtter.isActive(17800) && OttoOtter.isActive(17801),"partial stop failure lost ownership or skipped clean handle");
    OtterProxy.failStopHandle=0;
    OttoOtter.stop();
    ok(!OttoOtter.isActive(17800) && !OttoOtter.isActive(17801),"retry stop left active handle");

    OtterProxy.port=0; stopped=OtterProxy.stops;
    rejected(() -> OttoOtter.start("otter://zero",17800),"zero native port returned success");
    ok(OtterProxy.stops==stopped+1,"failed start did not stop native handle");
    OtterProxy.port=17801; OtterProxy.failStop=true;
    rejected(() -> OttoOtter.start("otter://bad-port",17800),"wrong port accepted");
    before=OtterProxy.starts;
    rejected(() -> OttoOtter.start("otter://replacement",17800),"failed cleanup lost ownership");
    ok(OtterProxy.starts==before,"failed cleanup allowed another native start");
    OtterProxy.failStop=false; OttoOtter.stop(); OtterProxy.port=17800;
    ok(OttoOtter.start("otter://again",17800)==17800,"explicit cleanup did not allow restart");
    OttoOtter.stop();

    Context ctx=new Context(); Pending first=new Pending(ctx);
    ParcelFileDescriptor fd=new ParcelFileDescriptor(42);
    ok(OttoVpn.INSTANCE.onEstablished$main(first.generation,fd),"matching establish rejected");
    ok(first.done(2000)==42 && OttoVpn.isActive(),"establish waiter or activity incorrect");
    OttoVpn.stop(ctx); ok(fd.closes==1 && !OttoVpn.isActive(),"stop did not close unique fd");
    OttoVpn.stop(ctx); ok(fd.closes==1,"second stop closed fd twice");

    Pending revoked=new Pending(ctx); ParcelFileDescriptor revFd=new ParcelFileDescriptor(43);
    OttoVpn.INSTANCE.onEstablished$main(revoked.generation,revFd); ok(revoked.done(2000)==43,"revoke setup");
    OttoVpn.INSTANCE.onRevoked$main(revoked.generation);
    ok(!OttoVpn.isActive() && revFd.closes==1,"revoke kept active descriptor");

    Pending stale=new Pending(ctx); OttoVpn.stop(ctx);
    ok(stale.done(2000)==-6,"stop did not wake pending request");
    Pending current=new Pending(ctx); ParcelFileDescriptor late=new ParcelFileDescriptor(44);
    ok(!OttoVpn.INSTANCE.onEstablished$main(stale.generation,late) && late.closes==1,"late establish leaked fd");
    OttoVpn.INSTANCE.onRevoked$main(stale.generation);
    OttoVpn.INSTANCE.onFailed$main(stale.generation);
    ok(OttoVpn.INSTANCE.isRequested$main(current.generation),"old revoke/fail cancelled new request");
    ParcelFileDescriptor currentFd=new ParcelFileDescriptor(45);
    ok(OttoVpn.INSTANCE.onEstablished$main(current.generation,currentFd),"new generation establish rejected");
    ok(current.done(2000)==45,"new generation result");
    OttoVpn.INSTANCE.onRevoked$main(stale.generation);
    ok(OttoVpn.isActive() && currentFd.closes==0,"old destroy cleared current fd");
    OttoVpn.stop(ctx); ok(currentFd.closes==1,"current fd cleanup");

    Pending failed=new Pending(ctx); OttoVpn.INSTANCE.onFailed$main(failed.generation);
    ok(failed.done(2000)==-5 && !OttoVpn.isActive(),"establish failure did not wake waiter");
    Context bad=new Context(); bad.failStart=true;
    ok(OttoVpn.requestStart(bad)==-4 && bad.stops==1,"service-start failure did not clean up");

    Pending interrupted=new Pending(ctx); interrupted.thread.interrupt();
    ok(interrupted.done(2000)==-4 && !OttoVpn.isActive(),"interruption did not cancel");
    ParcelFileDescriptor afterInterrupt=new ParcelFileDescriptor(46);
    ok(!OttoVpn.INSTANCE.onEstablished$main(interrupted.generation,afterInterrupt) && afterInterrupt.closes==1,"interrupted late fd leaked");

    Pending timeout=new Pending(ctx); ok(timeout.done(14000)==-1,"timeout did not return -1");
    ParcelFileDescriptor afterTimeout=new ParcelFileDescriptor(47);
    ok(!OttoVpn.INSTANCE.onEstablished$main(timeout.generation,afterTimeout) && afterTimeout.closes==1 && !OttoVpn.isActive(),"timeout late fd became active");

    VpnService.permission=new Intent(); Context permission=new Context();
    ok(OttoVpn.requestStart(permission)==-2 && permission.activities==1 && permission.starts.isEmpty(),"permission flow started service prematurely");
    permission.failActivity=true; ok(OttoVpn.requestStart(permission)==-4,"permission activity failure accepted");

    // ensurePermission contracts: no activity, finishing activity, grant/cancel, serialization, detach
    ok(OttoVpn.ensurePermission(permission)==-3,"ensurePermission succeeded without activity");
    Activity finishing=new Activity(); finishing.finishing=true;
    OttoVpn.INSTANCE.attachActivity$main(finishing);
    ok(OttoVpn.ensurePermission(permission)==-3,"ensurePermission used finishing activity");

    Activity act=new Activity();
    OttoVpn.INSTANCE.attachActivity$main(act);
    CountDownLatch dialogOpen=new CountDownLatch(1);
    act.onStartConsent=() -> dialogOpen.countDown();
    AtomicInteger c1=new AtomicInteger(-999), c2=new AtomicInteger(-999);
    Thread t1=new Thread(() -> c1.set(OttoVpn.ensurePermission(permission)));
    t1.start();
    ok(dialogOpen.await(2,TimeUnit.SECONDS),"consent dialog was not launched");
    Thread t2=new Thread(() -> c2.set(OttoVpn.ensurePermission(permission)));
    t2.start();
    Thread.sleep(100);
    ok(act.startedRequests==1,"concurrent ensurePermission launched second dialog");
    VpnService.permission=null;
    OttoVpn.INSTANCE.onConsentResult$main(OttoVpn.REQ_CONSENT,Activity.RESULT_OK);
    t1.join(2000); t2.join(2000);
    ok(!t1.isAlive() && !t2.isAlive() && c1.get()==0 && c2.get()==0,"serialized ensurePermission failed");
    ok(act.startedRequests==1,"second ensurePermission re-prompted after grant");

    // detachActivity unblocks pending consent waiter when activity is finishing
    VpnService.permission=new Intent();
    CountDownLatch dialogOpen2=new CountDownLatch(1);
    act.onStartConsent=() -> dialogOpen2.countDown();
    AtomicInteger c3=new AtomicInteger(-999);
    Thread t3=new Thread(() -> c3.set(OttoVpn.ensurePermission(permission)));
    t3.start();
    ok(dialogOpen2.await(2,TimeUnit.SECONDS),"second consent dialog was not launched");
    act.finishing=true;
    OttoVpn.INSTANCE.detachActivity$main(act);
    t3.join(2000);
    ok(!t3.isAlive() && c3.get()==-6,"detachActivity did not unblock consent waiter");
    VpnService.permission=null;

    // OttoOtter uses startWithVpnService when VPN is active
    Pending vpnForOtter=new Pending(ctx);
    OttoVpnService.current=new OttoVpnService();
    ParcelFileDescriptor otterVpnFd=new ParcelFileDescriptor(48);
    ok(OttoVpn.INSTANCE.onEstablished$main(vpnForOtter.generation,otterVpnFd),"vpn establish for otter");
    ok(vpnForOtter.done(2000)==48 && OttoVpn.service()!=null,"vpn service missing while active");
    int vpnStartsBefore=OtterProxy.vpnStarts;
    ok(OttoOtter.start("otter://with-vpn",17800)==17800,"otter with vpn failed");
    ok(OtterProxy.vpnStarts==vpnStartsBefore+1,"otter did not use startWithVpnService while vpn active");
    OttoOtter.stop();
    OttoVpn.stop(ctx);
    OttoVpnService.current=null;

    System.out.println("Android Kotlin lifecycle contracts passed: "+checks+" assertions (mock Android/native only)");
  }
}
