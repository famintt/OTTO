package com.famintt.otto

import android.content.Intent
import android.os.Bundle
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    // VPN 授权窗口必须由 Activity 拉起，授权结果也要在这里接回来
    OttoVpn.attachActivity(this)
  }

  override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
    super.onActivityResult(requestCode, resultCode, data)
    OttoVpn.onConsentResult(requestCode, resultCode)
  }

  override fun onDestroy() {
    OttoVpn.detachActivity(this)
    super.onDestroy()
  }
}
