"""One advanced-operation contract suite for the pinned JVM and native host."""
import copy
import json
import urllib.request
from nextcloud_advanced_peer import peer, HISTORY, FILE

def nextcloud_advanced(base, secret, runtime_type):
    with peer() as (server, state, _, tree, counts, grants, stats):
        runtime = runtime_type(base, secret)
        account = None
        handles = set()
        try:
            start = runtime.command("POST", "/storage/start", {"protocol":"Nextcloud","server":server+"/nc"})
            assert runtime.command("POST","/storage/poll",{"handle":start["handle"]})["status"]=="pending"
            account = runtime.command("POST","/storage/poll",{"handle":start["handle"]})["account"]["id"]
            def connect(connection="stable", readonly=False, protocol="Nextcloud"):
                config = {"protocol":protocol,"host":server+"/nc","username":"","password":"",
                          "extras":{"cloud":{"accountId":account,"connectionId":connection,"rootId":"/selected","readOnly":readonly}}}
                handle=runtime.command("POST","/networks",{"callbackId":"advanced","config":config})["id"]
                handles.add(handle)
                return handle
            handle=connect()
            path={"path":"/中文 &.txt","reference":{"id":tree[FILE]["id"]}}
            def call(op, status=200, connection=handle, **values):
                return runtime.command("POST","/networks/advanced/"+op,{"handle":connection,**values},status=status)
            def read(version, status=200):
                transfer=call("version-read",version=version)["id"]
                result=bytearray()
                try:
                    while True:
                        request=urllib.request.Request(runtime.base+"/api/web-ui/platform/networks/downloads?handle="+transfer,
                            headers={"X-FolderSpan-WebUi-Session":runtime.token,"X-FolderSpan-WebUi-Version":"1"})
                        try:
                            response=urllib.request.urlopen(request,timeout=15)
                        except urllib.error.HTTPError as error:
                            assert error.code==status, (error.code,status,error.read())
                            return None
                        with response:
                            assert response.status==status
                            chunk=response.read()
                            assert len(chunk)<=65536
                            result.extend(chunk)
                            if response.headers["X-FolderSpan-End"]=="true":
                                return bytes(result)
                finally:
                    runtime.command("DELETE","/resources?handle="+transfer)
            caps=call("capabilities",path=path)
            assert caps["features"]["RESUMABLE_UPLOAD"]=="UNSUPPORTED"
            assert all(caps["features"][k]=="AVAILABLE" for k in ["LIST_VERSIONS","READ_VERSION","RESTORE_VERSION","LIST_SHARES","CREATE_LINK","INVITE_USER","REVOKE_SHARE"]),caps
            assert set(caps["shareRoles"])=={"reader","writer","reader+reshare","writer+reshare"} and caps["shareExpiry"]
            missing=call("capabilities",path={"path":"/absent"})
            assert not missing.get("features",{})
            readonly=connect(readonly=True)
            readcaps=call("capabilities",connection=readonly,path=path)
            assert readcaps["features"]["LIST_VERSIONS"]=="AVAILABLE" and readcaps["features"]["RESTORE_VERSION"]=="PERMISSION_DENIED"
            directory=call("capabilities",path={"path":"/paged"})
            assert directory["features"]["LIST_VERSIONS"]=="UNSUPPORTED"
            for code, availability in [(401,"AUTHORIZATION_REQUIRED"),(403,"PERMISSION_DENIED"),(404,"UNSUPPORTED"),(405,"UNSUPPORTED"),(501,"UNSUPPORTED")]:
                state["versionsStatus"]=code
                assert call("capabilities",path=path)["features"]["LIST_VERSIONS"]==availability
            state.pop("versionsStatus")
            for code, availability in [(401,"AUTHORIZATION_REQUIRED"),(403,"PERMISSION_DENIED"),(404,"UNSUPPORTED"),(405,"UNSUPPORTED"),(501,"UNSUPPORTED")]:
                state["sharesStatus"]=code
                assert call("capabilities",path=path)["features"]["LIST_SHARES"]==availability
            state.pop("sharesStatus")
            page=call("versions",path=path)
            assert page.get("nextCursor") is None and len(page["entries"])==2,page
            versions=page["entries"]
            binding=json.dumps(["Nextcloud",account,"stable","/selected",""],ensure_ascii=False,separators=(",",":"))
            for version in versions:
                assert version["connectionBinding"]==binding and version["file"]["reference"]["id"]==tree[FILE]["id"]
                assert version["size"]==len(HISTORY[version["id"]]) and version["updatedDate"]==int(version["id"])*1000
                assert read(version)==HISTORY[version["id"]]
            call("versions",path=path,cursor="",status=400)
            other=connect("other")
            call("version-restore",connection=other,version=versions[0],confirmed=True,status=400)
            call("version-restore",version=versions[0],status=400)
            call("version-restore",connection=readonly,version=versions[0],confirmed=True,status=500)
            restored=call("version-restore",version=versions[0],confirmed=True)
            assert restored["size"]==len(HISTORY[versions[0]["id"]]) and tree[FILE]["data"]==HISTORY[versions[0]["id"]]
            before=stats["restores"]
            state["mode"]="restore-failed"
            call("version-restore",version=versions[1],confirmed=True,status=500)
            assert stats["restores"]==before+1 and tree[FILE]["data"]==HISTORY[versions[1]["id"]]
            state["mode"]="duplicate-history"
            call("versions",path=path,status=409)
            state["mode"]="normal"
            assert call("shares",path=path)["entries"]==[]
            request={"kind":"LINK","role":"reader"}
            call("share-create",path=path,shareRequest=request,status=400)
            call("share-create",connection=readonly,path=path,shareRequest=request,confirmed=True,status=500)
            before=stats["creates"]
            for bad in [{"kind":"INVITATION","role":"reader"}, {"kind":"LINK","role":"bad"},
                        {"kind":"LINK","role":"reader","recipient":"someone"},
                        {"kind":"LINK","role":"reader","expiresAt":0}]:
                call("share-create",path=path,shareRequest=bad,confirmed=True,status=400)
            assert stats["creates"]==before
            link=call("share-create",path=path,shareRequest=request,confirmed=True)
            assert link["kind"]=="LINK" and link["role"]=="reader" and link.get("recipient") is None and link["canRevoke"]
            invite=call("share-create",path=path,shareRequest={"kind":"INVITATION","role":"writer+reshare","recipient":"bob"},confirmed=True)
            assert invite["recipient"]=="bob" and invite["kind"]=="INVITATION" and invite["role"]=="writer+reshare"
            shares=call("shares",path=path)
            assert {s["id"] for s in shares["entries"]}=={link["id"],invite["id"]}
            call("shares",path=path,cursor="",status=400)
            call("share-revoke",connection=other,share=link,status=400)
            changed=copy.deepcopy(link);changed["file"]["reference"]["id"]="9999999"
            call("share-revoke",share=changed,status=400)
            grants[link["id"]]["uid_owner"]=grants[link["id"]]["uid_initiator"]="someone-else"
            call("share-revoke",share=link,status=400)
            grants[link["id"]]["uid_owner"]="alice-uid"
            call("share-revoke",share=link)
            assert call("share-revoke",share=invite)=={}
            assert not grants
            import time
            deadline=int((time.time()+4*86400)*1000)
            expires=call("share-create",path=path,shareRequest={**request,"expiresAt":deadline},confirmed=True)
            assert 0<expires["expiresAt"]<=deadline and stats["zoneReads"]>0
            call("share-revoke",share=expires)
            call("share-create",path=path,shareRequest={"kind":"INVITATION","role":"reader","recipient":"bob","expiresAt":deadline},confirmed=True,status=400)
            for mode in ["bad-share-role","bad-share-path","bad-share-expiry"]:
                state["mode"]=mode
                before=stats["deletes"]
                call("share-create",path=path,shareRequest={**request,"expiresAt":deadline},confirmed=True,status=409)
                assert not grants and stats["deletes"]==before+1,(mode,grants,stats)
            state["mode"]="unknown-share-id"
            before=stats["deletes"]
            call("share-create",path=path,shareRequest=request,confirmed=True,status=409)
            assert len(grants)==1 and stats["deletes"]==before
            grants.clear()
            state["mode"]="normal"
            call("upload-start",path=path,size=1024,status=500)
            generic=connect(protocol="WebDav")
            assert not call("capabilities",connection=generic).get("features",{})
            call("versions",connection=generic,path=path,status=500)
            call("shares",connection=generic,path=path,status=500)
            call("version-restore",connection=generic,status=400)
            call("share-create",connection=generic,status=400)
            call("share-revoke",connection=generic,status=400)
            assert read({**versions[0],"connectionBinding":"wrong"},status=400) is None
            owner=call("upload-persistence-owner")
            assert owner==call("upload-persistence-owner",connection=generic) and len(owner)==36
            reference={"sessionId":"00000000-0000-0000-0000-000000000001","ownerRuntimeId":owner,
                       "connectionId":"network:Nextcloud:stable","source":{},"target":{"protocol":"Network","path":path["path"]},
                       "sourceVersion":"sha256:synthetic","confirmedOffset":0}
            assert call("upload-persistence-load",uploadReference=reference) is None
            assert call("upload-persistence-delete",uploadReference=reference) is True
            call("upload-persistence-load",uploadReference={**reference,"connectionId":"wrong"},status=400)
            call("upload-persistence-load",uploadReference={**reference,"ownerRuntimeId":"other-runtime"},status=409)
            call("upload-persistence-load",uploadReference={**reference,"sessionId":"not-uuid"},status=400)
            call("upload-persistence-load",uploadReference={**reference,"confirmedOffset":-1},status=400)
            assert not state["failures"] and not grants
        finally:
            for handle in handles:
                runtime.command("DELETE","/resources?handle="+handle)
            if account:
                runtime.command("POST","/storage/remove",{"id":account})
            runtime.close()
