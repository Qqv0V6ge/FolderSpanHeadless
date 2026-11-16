"""Identical native history/sharing probes for the fixed JVM and Rust host."""
import copy
import json
import time
import urllib.error
import urllib.request
from seafile_advanced_peer import peer, FILE, DIRECTORY, OLD, A, B, VERSIONS
from storage_peer import LIB_A

def seafile_advanced(base,secret,runtime_type):
    with peer() as (server,state,_,tree,ordinary,grants,invitations,counts):
        runtime=runtime_type(base,secret)
        accounts,handles=[],set()
        try:
            def connect(identity="stable",readonly=False,repo=False):
                account=runtime.command("POST","/storage/seafile",{"server":server+("/repo" if repo else "/sf"),
                    "token":"private-repo-rw" if repo else "private-seafile","repoToken":repo})
                accounts.append(account["id"])
                handle=runtime.command("POST","/networks",{"callbackId":"seafile-advanced","config":{
                    "protocol":"Seafile","host":account["server"],"username":"","password":"","extras":{"cloud":{
                        "accountId":account["id"],"connectionId":identity,"rootId":"/selected","libraryId":LIB_A,
                        "readOnly":readonly,"seafileRepoToken":repo}}}})["id"]
                handles.add(handle)
                return handle,account["id"]
            handle,account=connect()
            readonly,_=connect(readonly=True)
            other,_=connect("other")
            repo,_=connect(repo=True)
            file={"path":FILE[len("/selected"):]}
            directory={"path":DIRECTORY[len("/selected"):]}
            def call(op,status=200,connection=handle,**values):
                return runtime.command("POST","/networks/advanced/"+op,{"handle":connection,**values},status=status)
            def read(version,status=200):
                transfer=call("version-read",version=version)["id"]
                result=bytearray()
                try:
                    while True:
                        request=urllib.request.Request(runtime.base+"/api/web-ui/platform/networks/downloads?handle="+transfer,
                            headers={"X-FolderSpan-WebUi-Session":runtime.token,"X-FolderSpan-WebUi-Version":"1"})
                        try:
                            response=urllib.request.urlopen(request,timeout=15)
                        except urllib.error.HTTPError as error:
                            assert error.code==status,(error.code,status,error.read())
                            return None
                        with response:
                            assert response.status==status
                            data=response.read()
                            assert len(data)<=65536
                            result.extend(data)
                            if response.headers["X-FolderSpan-End"]=="true":
                                return bytes(result)
                finally:
                    runtime.command("DELETE","/resources?handle="+transfer)
            caps=call("capabilities",path=file)
            assert caps["features"]["RESUMABLE_UPLOAD"]=="UNSUPPORTED"
            assert caps["features"]["INVITE_USER"]=="UNSUPPORTED"
            assert all(caps["features"][key]=="AVAILABLE" for key in ["LIST_VERSIONS","READ_VERSION","RESTORE_VERSION","LIST_SHARES","CREATE_LINK","REVOKE_SHARE"]),caps
            assert set(caps["shareRoles"])=={"reader","writer"} and caps["shareExpiry"]
            assert call("capabilities",connection=readonly,path=file)["features"]["RESTORE_VERSION"]=="PERMISSION_DENIED"
            assert not call("capabilities",connection=repo,path=file).get("features",{})
            assert call("capabilities",path=directory)["features"]["INVITE_USER"]=="AVAILABLE"
            assert call("capabilities",path=directory)["features"]["LIST_VERSIONS"]=="UNSUPPORTED"
            assert not call("capabilities",path={"path":"/missing"}).get("features",{})
            for code,result in [(401,"AUTHORIZATION_REQUIRED"),(403,"PERMISSION_DENIED"),(404,"UNSUPPORTED"),(405,"UNSUPPORTED"),(501,"UNSUPPORTED")]:
                state["historyStatus"]=code
                assert call("capabilities",path=file)["features"]["LIST_VERSIONS"]==result
            state.pop("historyStatus")
            for code,result in [(401,"AUTHORIZATION_REQUIRED"),(403,"PERMISSION_DENIED"),(404,"UNSUPPORTED"),(405,"UNSUPPORTED"),(501,"UNSUPPORTED")]:
                state["linksStatus"]=code
                assert call("capabilities",path=file)["features"]["LIST_SHARES"]==result
            state.pop("linksStatus")
            first=call("versions",path=file)
            assert len(first["entries"])==1 and first["entries"][0]["id"]==A
            cursor=json.loads(first["nextCursor"])
            assert cursor=={"file":file["path"],"path":OLD,"commit":B}
            second=call("versions",path=file,cursor=first["nextCursor"])
            assert second.get("nextCursor") is None and len(second["entries"])==1 and second["entries"][0]["id"]==B
            versions=first["entries"]+second["entries"]
            binding=json.dumps(["Seafile",account,"stable","/selected",LIB_A],separators=(",",":"))
            for v in versions:
                assert v["connectionBinding"]==binding and v["updatedDate"]==1577836800000
                assert v["file"]["reference"]["ancestorId"]==LIB_A
                assert read(v)==VERSIONS[v["id"]]
            for bad in [{**cursor,"file":"/other"},{**cursor,"path":"/outside"},{**cursor,"commit":"bad"}]:
                call("versions",path=file,cursor=json.dumps(bad),status=400)
            call("versions",connection=repo,path=file,status=500)
            call("versions",path=directory,status=409)
            forged=copy.deepcopy(versions[0]);forged["id"]="c"*40
            assert read(forged,status=409) is None
            bad=copy.deepcopy(versions[0]);bad["file"]["reference"]["ancestorId"]="other-library"
            assert read(bad,status=400) is None
            bad=copy.deepcopy(versions[0]);bad["file"]["reference"]["ancestorPath"]="/outside"
            assert read(bad,status=400) is None
            call("version-restore",version=versions[0],status=400)
            call("version-restore",connection=other,version=versions[0],confirmed=True,status=400)
            call("version-restore",version=versions[1],confirmed=True,status=400)
            readonly_version=copy.deepcopy(versions[0])
            readonly_version["connectionBinding"]=call("versions",connection=readonly,path=file)["entries"][0]["connectionBinding"]
            call("version-restore",connection=readonly,version=readonly_version,confirmed=True,status=409)
            restored=call("version-restore",version=versions[0],confirmed=True)
            assert restored["size"]==len(VERSIONS[A]) and tree[FILE]==VERSIONS[A]
            before=counts["restores"]
            state["mode"]="restore-failed"
            call("version-restore",version=versions[0],confirmed=True,status=500)
            assert counts["restores"]==before+1 and tree[FILE]==VERSIONS[A]
            state["mode"]="restore-wrong"
            call("version-restore",version=versions[0],confirmed=True,status=409)
            for mode,status in [("history-duplicate",409),("history-oversize",409),("history-escape",400),("history-bad-id",400)]:
                state["mode"]=mode
                call("versions",path=file,status=status)
            state["mode"]="normal"
            assert call("shares",path=file)["entries"]==[]
            request={"kind":"LINK","role":"reader"}
            call("share-create",path=file,shareRequest=request,status=400)
            call("share-create",connection=readonly,path=file,shareRequest=request,confirmed=True,status=500)
            call("share-create",connection=repo,path=file,shareRequest=request,confirmed=True,status=500)
            call("share-create",path=file,shareRequest={"kind":"LINK","role":"writer"},confirmed=True,status=400)
            deadline=int((time.time()+4*86400)*1000)
            link=call("share-create",path=file,shareRequest={**request,"expiresAt":deadline},confirmed=True)
            assert link["expiresAt"]==deadline and link["role"]=="reader" and link["connectionBinding"]==binding
            call("share-revoke",connection=other,share=link,status=400)
            assert call("share-revoke",share=link)=={} and not grants
            for mode,status in [("link-wrong-role",409),("link-wrong-path",400),("link-bad-expiry",409)]:
                state["mode"]=mode
                before=counts["deletes"]
                call("share-create",path=file,shareRequest={**request,"expiresAt":deadline},confirmed=True,status=status)
                assert not grants and counts["deletes"]==before+1,(mode,grants,counts)
            state["mode"]="link-wrong-role";state["deleteStatus"]=500
            call("share-create",path=file,shareRequest=request,confirmed=True,status=409)
            assert len(grants)==1
            grants.clear();state.pop("deleteStatus")
            for mode,status in [("link-unknown",409),("link-create-failed",500)]:
                state["mode"]=mode
                before=counts["deletes"],counts["creates"]
                call("share-create",path=file,shareRequest=request,confirmed=True,status=status)
                assert len(grants)==1 and counts["deletes"]==before[0] and counts["creates"]==before[1]+1
                grants.clear()
            state["mode"]="normal";state["pagedLinks"]=True
            page=call("shares",path=file)
            assert len(page["entries"])==100 and page["nextCursor"]=="2"
            assert call("shares",path=file,cursor="2")["entries"]==[]
            state.pop("pagedLinks")
            call("shares",path=file,cursor="bad",status=409)
            call("shares",path=file,cursor="0",status=400)
            invitation={"kind":"INVITATION","role":"writer","recipient":"bob"}
            call("share-create",path=file,shareRequest=invitation,confirmed=True,status=500)
            call("share-create",path=directory,shareRequest={**invitation,"expiresAt":deadline},confirmed=True,status=400)
            grant=call("share-create",path=directory,shareRequest=invitation,confirmed=True)
            assert grant["kind"]=="INVITATION" and grant["recipient"]=="bob" and grant["role"]=="writer"
            assert call("shares",path=directory)["entries"][0]["id"]==grant["id"]
            before=counts["invites"]
            call("share-create",path=directory,shareRequest=invitation,confirmed=True,status=409)
            assert counts["invites"]==before
            call("share-revoke",share=grant)
            assert not invitations
            for mode in ["invitation-wrong-role","invitation-partial"]:
                state["mode"]=mode
                before=counts["invitationDeletes"]
                call("share-create",path=directory,shareRequest=invitation,confirmed=True,status=409)
                assert not invitations and counts["invitationDeletes"]==before+1
            state["mode"]="invitation-unknown"
            before=counts["invitationDeletes"]
            call("share-create",path=directory,shareRequest=invitation,confirmed=True,status=409)
            assert len(invitations)==1 and counts["invitationDeletes"]==before
            invitations.clear();state["mode"]="normal"
            assert not ordinary["failures"] and not state["failures"]
        finally:
            for handle in handles:
                runtime.command("DELETE","/resources?handle="+handle)
            for account in accounts:
                runtime.command("POST","/storage/remove",{"id":account})
            runtime.close()
